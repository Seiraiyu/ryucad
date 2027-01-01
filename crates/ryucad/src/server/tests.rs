use super::*;

use crate::doc::files::Manifest;
use crate::doc::id::Id;
use crate::doc::project::{MANIFEST, write_json};
use crate::error::Code;
use crate::live::{self, Live};
use crate::mesh;
use crate::notify::Topic;
use crate::proto::{Raw, Request};
use crate::session::Session;
use crate::units::Unit;
use crate::view::Camera;
use ryu_session::job::Job;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;

use crate::geometry::normal_to_face;
use crate::part::part_id;
use crate::scene::{RenderAsk, draw_body, meshes, render_scene};
use crate::testing::{
    RENDER_BUDGET, call, call_live, drain, fresh, render_pixels, with_datums, with_helix,
    with_part, with_sketch,
};

/// #676: a reference's faces that don't mesh are warned of in every
/// mesh answer, JSON, binary and compact alike, a part's and an
/// assembly's.
#[test]
fn every_mesh_answer_warns_of_a_references_unmeshed_faces() {
    // #676: the JSON answer warned of them, binary and compact (`--out`)
    // didn't. #1779: kernel work made FTC 07 mesh whole, so a fault is put
    // into the held mesh of a small reference instead.
    let (_dir, mut s) = fresh();
    let file = crate::import::tests::occt_path("box_ap214.stp");
    call(&mut s, "import", json!({"path": file, "part": "f"})).unwrap();
    let unmeshed = |v: &Value| -> Vec<Value> {
        v["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["code"] == "reference_faces_unmeshed")
            .cloned()
            .collect()
    };
    // Whole, it warns of nothing; then one of its faces is left out.
    let first = call(&mut s, "mesh.get", json!({"part": "f"})).unwrap();
    assert!(unmeshed(&first).is_empty(), "{first}");
    let part = Id::parse("f", "part").unwrap();
    let rebuilt = s.rebuilt(&part).unwrap();
    let b = rebuilt
        .features
        .iter()
        .find_map(|(_, o)| {
            o.as_ref()
                .ok()?
                .solids()
                .first()
                .map(|(_, b)| std::sync::Arc::clone(b))
        })
        .unwrap();
    assert!(b.reference, "the import keeps its file as a reference");
    let face = b.body.faces().next().unwrap();
    s.caches_mut().meshes_mut().fault_face(&b.hash, face);
    let want = unmeshed(&call(&mut s, "mesh.get", json!({"part": "f"})).unwrap());
    assert_eq!(want.len(), 1, "{want:?}");
    for transfer in ["binary", "compact"] {
        let req = Request::from_rpc("mesh.get", Some(json!({"part": "f", "transfer": transfer})))
            .unwrap();
        let a = answer_live(&mut s, None, None, req).unwrap();
        assert_eq!(unmeshed(&a.result), want, "{transfer}");
    }
    // An assembly's occurrence of it warns as the part does, once for
    // the two instances sharing its body.
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    for id in ["i", "j"] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id, "of": "f"}),
        )
        .unwrap();
    }
    let got = unmeshed(&call(&mut s, "mesh.get", json!({"part": "frame"})).unwrap());
    assert_eq!(got, want, "json");
    for transfer in ["binary", "compact"] {
        let req = Request::from_rpc(
            "mesh.get",
            Some(json!({"part": "frame", "transfer": transfer})),
        )
        .unwrap();
        let a = answer_live(&mut s, None, None, req).unwrap();
        assert_eq!(unmeshed(&a.result), want, "assembly, {transfer}");
    }
}

/// #2360: a render drew a solid without a face that didn't mesh, and said
/// nothing. It names the face, as a mesh answer does, and so does an
/// assembly's, once for the occurrences that share the body; what is
/// hidden is not said.
#[test]
fn a_render_says_which_faces_it_left_out() {
    let (_dir, mut s) = crate::assembly::tests::project();
    let render = |s: &mut Session, part: &str, hidden: &[&str]| -> Vec<Value> {
        let req = Request::from_rpc(
            "render",
            Some(json!({"part": part, "view": "iso", "width": 64, "height": 48, "hidden": hidden})),
        )
        .unwrap();
        let v = answer_live(s, None, None, req).unwrap().result;
        v["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["code"] == "mesh_faults")
            .cloned()
            .collect()
    };
    for id in ["i", "j"] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "id": id, "of": "plate"}),
        )
        .unwrap();
    }
    assert!(render(&mut s, "plate", &[]).is_empty());
    assert!(render(&mut s, "frame", &[]).is_empty());
    let plate = Id::parse("plate", "part").unwrap();
    let rebuilt = s.rebuilt(&plate).unwrap();
    let (solid, b) = rebuilt
        .features
        .iter()
        .find_map(|(_, o)| {
            let (id, b) = o.as_ref().ok()?.solids().first()?.clone();
            Some((id, b))
        })
        .unwrap();
    let face = b.body.faces().next().unwrap();
    let name = b.body.face(face).unwrap().name;
    s.caches_mut().meshes_mut().fault_face(&b.hash, face);
    let got = render(&mut s, "plate", &[]);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(
        got[0]["faces"],
        json!([{"entity": format!("plate/{solid}/{name}"), "kind": "BadDomain"}])
    );
    // As the command line prints it: the message alone (#2417).
    let printed = crate::cli::lifted(
        &["ryucad", "render", "plate", "--out", "x.png"],
        json!({"warnings": got}),
    );
    assert_eq!(printed.len(), 1);
    let named = format!("plate/{solid}/{name} (BadDomain)");
    assert!(printed[0].contains(&named), "{printed:?}");
    assert_eq!(render(&mut s, "frame", &[]), got, "an assembly's");
    let all = call(&mut s, "mesh.get", json!({"part": "plate"})).unwrap();
    assert_eq!(all["warnings"], json!(got), "a mesh answer");
    let hidden = format!("plate/{solid}");
    assert!(render(&mut s, "plate", &[&hidden]).is_empty());
}

/// #400: a render stops once its geometry passes its budget, naming
/// how many occurrences it drew; under a budget that holds it, it
/// draws as before.
#[test]
fn a_render_past_its_budget_is_refused_and_one_within_it_draws() {
    let (dir, mut s) = crate::assembly::tests::project();
    let add = |s: &mut Session, v: Value| call(s, "feature.add", v).unwrap();
    add(
        &mut s,
        json!({"part": "frame", "type": "instance", "id": "i", "of": "plate"}),
    );
    add(
        &mut s,
        json!({"part": "frame", "type": "instance_pattern", "id": "row",
               "instances": ["i"], "direction": "x", "spacing": "200 mm", "count": 200}),
    );
    let ask = |slot: &mut Option<Session>, budget: usize| {
        RENDER_BUDGET.with(|b| b.set(Some(budget)));
        let req = Request::from_rpc(
            "render",
            Some(json!({"part": "frame", "view": "iso", "width": 64, "height": 48})),
        )
        .unwrap();
        let a = handle_safely(slot, None, None, dir.path(), req);
        RENDER_BUDGET.with(|b| b.set(None));
        a
    };
    let mut slot = Some(Session::open(dir.path()).unwrap());
    let e = ask(&mut slot, 64 * 1024).unwrap_err();
    // The meshes it made count against its budget, and a refused
    // render leaves none of them in the session's mesh cache (#407).
    let held = slot.as_ref().unwrap().caches().meshes();
    assert_eq!((held.len(), held.bytes()), (0, 0), "{e}");
    assert_eq!(e.code, Code::RenderTooLarge, "{e}");
    assert_eq!(e.details["occurrences"], 200);
    assert!(e.details["drawn"].as_u64().unwrap() < 200, "{e}");
    assert_eq!(e.details["budget"], 64 * 1024);
    assert!(e.message.contains("--hidden"), "{e}");
    let a = ask(&mut slot, 1 << 30).unwrap();
    assert!(a.binary.is_some());
    // One that draws keeps what it meshed (the plate, once).
    assert_eq!(slot.as_ref().unwrap().caches().meshes().len(), 1);
    drop(s);
}

#[test]
fn a_render_of_an_annotation_shows_its_view_and_marks() {
    let (_dir, mut s, view) = crate::annotation::tests::drilled();
    let boss = crate::annotation::tests::on(&view, [0.045, 0.02, 0.011]);
    let marks = crate::proto::MarksArg {
        part: "plate".into(),
        short: Vec::new(),
        list: vec![json!({"kind": "arrow", "in": "view", "xy_m": [[0.0, 0.0], boss]})],
    };
    let a = crate::annotation::create(
        &mut s,
        crate::annotation::By::agent("agent"),
        &[],
        "move it",
        Some(view.clone()),
        Some(&marks),
        &Default::default(),
    )
    .unwrap();
    let id = a["annotation"]["id"].as_str().unwrap().to_owned();
    let png = |s: &mut Session, p: Value| {
        let a = answer_live(s, None, None, Request::from_rpc("render", Some(p)).unwrap()).unwrap();
        (a.result.clone(), a.binary.unwrap())
    };
    let (r, marked) = png(
        &mut s,
        json!({"annotation": id, "width": 400, "height": 300}),
    );
    assert_eq!(r["camera"], json!(crate::view::Camera::from(&view)));
    // The same view without the annotation: the arrow is the difference.
    let camera = json!({"eye": ["120 mm", "-100 mm", "90 mm"], "target": ["30 mm", "20 mm", "2.5 mm"],
                        "up": [0, 0, 1], "projection": {"orthographic": {"height": "80 mm"}}});
    let (_, bare) = png(
        &mut s,
        json!({"part": "plate", "camera": camera, "width": 400, "height": 300}),
    );
    assert_ne!(marked, bare);
    // Asked with a camera too, it is a usage error.
    let e = answer_live(
        &mut s,
        None,
        None,
        Request::from_rpc("render", Some(json!({"annotation": id, "camera": camera}))).unwrap(),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::Usage);
    // An annotation with no view can't be rendered so.
    let plain = crate::annotation::create(
        &mut s,
        crate::annotation::By::agent("agent"),
        &[],
        "words only",
        None,
        None,
        &Default::default(),
    )
    .unwrap();
    let e = answer_live(
        &mut s,
        None,
        None,
        Request::from_rpc(
            "render",
            Some(json!({"annotation": plain["annotation"]["id"]})),
        )
        .unwrap(),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
}

#[test]
fn renders_without_marks_asked_for_are_unchanged() {
    let (_dir, mut s, view) = crate::annotation::tests::drilled();
    let render = |s: &mut Session, annotations: bool| {
        let p = json!({"part": "plate", "view": "iso", "width": 200, "height": 150, "annotations": annotations});
        answer_live(s, None, None, Request::from_rpc("render", Some(p)).unwrap())
            .unwrap()
            .binary
            .unwrap()
    };
    let before = render(&mut s, false);
    let marks = crate::proto::MarksArg {
        part: "plate".into(),
        short: Vec::new(),
        list: vec![json!({"kind": "line", "in": "view", "xy_m": [[0.0, 0.0], [0.01, 0.0]]})],
    };
    crate::annotation::create(
        &mut s,
        crate::annotation::By::agent("agent"),
        &[],
        "a line",
        Some(view),
        Some(&marks),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(render(&mut s, false), before);
    assert_ne!(
        render(&mut s, true),
        before,
        "--annotations draws open marks"
    );
}

#[test]
fn an_annotation_rendered_beside_the_open_ones_is_drawn_once() {
    let (_dir, mut s, view) = crate::annotation::tests::drilled();
    let boss = crate::annotation::tests::on(&view, [0.045, 0.02, 0.011]);
    let pin = |x: f64| {
        vec![crate::proto::PinArg {
            reference: None,
            part: Some("plate".into()),
            point: Some([x, 0.02, 0.005].map(|v| json!(format!("{v} m")))),
            ..Default::default()
        }]
    };
    crate::annotation::create(
        &mut s,
        crate::annotation::By::agent("agent"),
        &pin(0.01),
        "older",
        Some(view.clone()),
        None,
        &Default::default(),
    )
    .unwrap();
    let marks = crate::proto::MarksArg {
        part: "plate".into(),
        short: Vec::new(),
        list: vec![json!({"kind": "arrow", "in": "view", "xy_m": [[0.0, 0.0], boss]})],
    };
    let asked = crate::annotation::create(
        &mut s,
        crate::annotation::By::agent("agent"),
        &pin(0.02),
        "move it",
        Some(view.clone()),
        Some(&marks),
        &Default::default(),
    )
    .unwrap();
    let id = asked["annotation"]["id"].as_str().unwrap().to_owned();
    let a = crate::annotation::one(&s, &id, None).unwrap();
    let scene = |s: &mut Session, all: bool| {
        let mut ask = RenderAsk::pick(
            "plate",
            crate::view::Camera::from(&view),
            Vec::new(),
            Default::default(),
        );
        ask.pick = false;
        ask.annotations = all;
        ask.annotation = Some(a.clone());
        render_scene(s, None, Vec::new(), ask).unwrap().g
    };
    // Alone: its arrow (a line and a head) and its pin by its place.
    let g = scene(&mut s, false);
    assert_eq!(g.overlay.len(), 2);
    let labels: Vec<&str> = g.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(labels, ["1"]);
    // Beside the open ones: still drawn once, its pin under its number
    // (the second open), the older one's under its own.
    let g = scene(&mut s, true);
    assert_eq!(g.overlay.len(), 2, "its marks once");
    let mut labels: Vec<&str> = g.labels.iter().map(|l| l.text.as_str()).collect();
    labels.sort_unstable();
    assert_eq!(labels, ["1", "2"], "each pin once, one numbering");
}

#[test]
fn a_scene_for_a_fixed_camera_holds_the_tagged_model() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 10, "y": 10, "z": 10}}),
    )
    .unwrap();
    let camera = crate::view::Camera {
        eye: [0.1, -0.1, 0.1],
        target: [0.005, 0.005, 0.005],
        up: [0.0, 0.0, 1.0],
        projection: crate::view::Projection::Orthographic { height: 0.05 },
    };
    let ask = RenderAsk::pick("p", camera.clone(), Vec::new(), Default::default());
    let scene = render_scene(&mut s, None, Vec::new(), ask).unwrap();
    assert_eq!(scene.camera, camera);
    assert_eq!(scene.g.tags.as_ref().unwrap().triangles.len(), 6);
    assert!(scene.g.labels.is_empty());
}

#[test]
fn a_tagged_scene_names_every_face_edge_and_vertex() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 10, "y": 10, "z": 10}}),
    )
    .unwrap();
    let part = Id::parse("p", "part").unwrap();
    let (_, m) = meshes(&mut s, &part, None, mesh::Quality::Normal)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let m = m.unwrap();
    let mut g = crate::render::Geometry {
        tags: Some(Default::default()),
        ..Default::default()
    };
    draw_body(
        &mut g,
        &m,
        &ryukei::geom::Rigid::IDENTITY,
        "p/b",
        &BTreeMap::new(),
        None,
        (None, &BTreeMap::new(), None, "p"),
        (false, true, false),
    );
    let t = g.tags.unwrap();
    assert_eq!(t.triangles.len(), 6, "a run of triangles per face");
    assert_eq!(
        t.triangles.iter().map(|(r, _)| r.len()).sum::<usize>(),
        g.triangles.len()
    );
    assert_eq!(t.lines.len(), 12, "every edge");
    assert_eq!(t.points.len(), 8, "every vertex");
    assert!(
        t.names
            .iter()
            .all(|n| n.starts_with("p/b/") && n.len() == 4 + 32)
    );
    // See-through, a face a compare paints stays opaque; the rest is
    // glass, its edges with it.
    let (name, red) = (t.names[0]["p/b/".len()..].to_owned(), [1.0, 0.0, 0.0]);
    let mut g = crate::render::Geometry::default();
    draw_body(
        &mut g,
        &m,
        &ryukei::geom::Rigid::IDENTITY,
        "p/b",
        &BTreeMap::new(),
        None,
        (None, &BTreeMap::from([(name, red)]), None, "p"),
        (false, true, true),
    );
    assert_eq!((g.triangles.len(), g.xray.len()), (2, 10));
    assert!(g.triangles.iter().all(|t| t.color == red));
    assert_eq!((g.lines.len(), g.xray_lines.len()), (0, 12));
}

#[test]
fn sheet_metal_through_the_protocol() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "s", "plane": "xy"}),
    )
    .unwrap();
    let mut ops = Vec::new();
    for (i, at) in [[0, 0], [60, 0], [60, 40], [0, 40]].into_iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("p{i}"), "end": format!("p{}", i % 4 + 1)}));
    }
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": ops}),
    )
    .unwrap();
    // A plate; a bare K-factor is a number.
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "base_flange", "id": "plate",
        "sketch": "s", "thickness": "1.5 mm", "radius": "1 mm", "allowance": {"k_factor": 0.44}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["thickness"]["m"], 0.0015);
    assert_eq!(r["feature"]["allowance"]["k_factor"]["value"], "0.44");
    // The right top edge, by its vertices.
    let body = call(&mut s, "inspect", json!({"part": "p", "feature": "plate"})).unwrap()["bodies"]
        [0]
    .clone();
    let at = |p: [f64; 3]| -> String {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k] * 1e-3).abs() < 1e-9))
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let (a, b) = (at([60.0, 0.0, 1.5]), at([60.0, 40.0, 1.5]));
    let edge = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .map(|e| format!("p/plate/{}", e["name"].as_str().unwrap()))
        .unwrap();
    // A flange: its target filled in; its length through an extent, as
    // the CLI's --length sends it; its radius its founder's.
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "flange", "id": "f",
        "edges": [edge], "angle": "90 deg", "extent": {"length": "20 mm"}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["target"], "plate", "{r}");
    assert_eq!(r["feature"]["length"]["m"], 0.02, "{r}");
    assert_eq!(r["feature"]["radius"]["m"], 0.001, "{r}");
    assert_eq!(
        r["feature"]["inherited"],
        json!(["radius", "relief"]),
        "{r}"
    );
    assert_eq!(r["feature"]["edges"], json!([edge]), "{r}");
    // An end set back with a relief, by vertex.
    let corner = format!("p/plate/{b}");
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f",
        "ends": [{"vertex": corner, "setback": "5 mm",
                  "relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}]}),
    )
    .unwrap();
    assert_eq!(r["feature"]["ends"][0]["vertex"], corner, "{r}");
    let rb = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    assert_eq!(rb["parts"][0]["failed"], 0, "{rb}");
    // Refusals made when written: a face where an edge goes, and an end
    // no edge of it has.
    let face = format!("p/plate/{}", body["faces"][0]["name"].as_str().unwrap());
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "edges": [face]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceWrongKind, "{e}");
    let far = format!("p/plate/{}", at([0.0, 0.0, 0.0]));
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f",
        "ends": [{"vertex": far, "setback": "1 mm"}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam, "{e}");
    // What the kernel refuses only rebuild tells: set back with no relief.
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "ends": [],
                                        "setback": "5 mm"}),
    )
    .unwrap();
    let rb = call(&mut s, "rebuild", json!({"part": "p"}));
    let e = rb.unwrap_err();
    let f = &e.details["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "f")
        .unwrap()["error"];
    assert_eq!(
        (f["code"].as_str(), f["details"]["reason"].as_str()),
        (Some("sheet_metal_failed"), Some("relief_needed")),
        "{f}"
    );
    // Deleting the base flange while the flange reads it.
    let e = call(
        &mut s,
        "feature.delete",
        json!({"part": "p", "id": "plate"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::HasDependents, "{e}");
}

#[test]
fn unfolds_and_refolds_through_the_protocol() {
    let (_dir, mut s) = fresh();
    crate::sheet_metal::tests::tray(&mut s, "p");
    let sheet = call(&mut s, "sheet.get", json!({"part": "p"})).unwrap();
    let bend = sheet["bends"][0]["bend"].as_str().unwrap().to_owned();
    let side = sheet["flanges"][0]["sides"][0][0]
        .as_str()
        .unwrap()
        .to_owned();
    // An unfold: its target filled in, its fixed face written `fixed`,
    // its allowance its founder's until it has its own.
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "unfold", "id": "u",
        "fixed_face": side, "bends": [{"bend": bend, "deduction": "2.2 mm"}]}),
    )
    .unwrap();
    assert_eq!(r["feature"]["target"], "plate", "{r}");
    assert_eq!(r["feature"]["fixed"], side, "{r}");
    assert_eq!(r["feature"]["bends"][0]["bend"], bend, "{r}");
    assert_eq!(r["feature"]["bends"][0]["deduction"]["m"], 0.0022, "{r}");
    assert_eq!(
        r["feature"]["allowance"]["k_factor"]["value"], "0.44",
        "{r}"
    );
    assert_eq!(r["feature"]["inherited"], json!(["allowance"]), "{r}");
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "u",
        "allowance": {"k_factor": "0.5"}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["inherited"], json!([]), "{r}");
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "u", "allowance": ""}),
    )
    .unwrap();
    assert_eq!(r["feature"]["inherited"], json!(["allowance"]), "{r}");
    // The rebuild report gives the flat.
    let rb = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let u = rb["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "u")
        .unwrap()
        .clone();
    assert_eq!(u["flat"]["bends"], 4, "{u}");
    assert_eq!(u["flat"]["partial"], false, "{u}");
    assert!(u["flat"]["box_m"][1][0].as_f64().unwrap() > 0.06, "{u}");
    // A refold, its unfold named.
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "refold", "id": "rf", "unfold": "u", "only": [bend]}),
    )
    .unwrap();
    assert_eq!(r["feature"]["unfold"], "u", "{r}");
    assert_eq!(r["feature"]["only"], json!([bend]), "{r}");
    let rb = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    assert_eq!(rb["parts"][0]["failed"], 0, "{rb}");
    // Refused when written: a side face where a bend goes; an unfold
    // the refold doesn't fold by; the unfold deleted while the refold
    // reads it.
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "u", "only": [side]}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["pointer"].as_str()),
        (Code::InvalidParam, Some("/only/0")),
        "{e}"
    );
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "rf", "unfold": "f"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["pointer"].as_str()),
        (Code::InvalidParam, Some("/unfold")),
        "{e}"
    );
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "u"})).unwrap_err();
    assert_eq!(e.code, Code::HasDependents, "{e}");
    // A field another type takes is refused.
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "rf", "angle": "90 deg"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam, "{e}");
}

#[test]
fn a_split_by_a_tool_is_checked_when_written_and_reports_its_sides() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "h", "params": {"x": 10, "y": 10, "z": 10}}),
    )
    .unwrap();
    add(
        &mut s,
        json!({"type": "box", "id": "t", "params": {"x": 12, "y": 12, "z": 10},
               "placement": {"origin": [-1, -1, 5]}}),
    )
    .unwrap();
    // Its own target, and a body the part hasn't, are refused.
    let e = add(
        &mut s,
        json!({"type": "split", "id": "x", "target": "h", "tool": "h"}),
    )
    .unwrap_err();
    assert_eq!(e.details["pointer"], "/tool/body", "{e}");
    let e = add(
        &mut s,
        json!({"type": "split", "id": "x", "target": "h", "tool": "zz"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound, "{e}");
    // Faces of two bodies.
    let face = |s: &mut Session, f: &str| {
        let v = call(s, "inspect", json!({"part": "p", "feature": f})).unwrap();
        format!(
            "p/{f}/{}",
            v["bodies"][0]["faces"][0]["name"].as_str().unwrap()
        )
    };
    let (fh, ft) = (face(&mut s, "h"), face(&mut s, "t"));
    let e = add(
        &mut s,
        json!({"type": "split", "id": "x", "target": "h", "tool_faces": [fh, ft]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::TargetsMixed, "{e}");
    add(
        &mut s,
        json!({"type": "split", "id": "sp", "target": "h", "tool": "t"}),
    )
    .unwrap();
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let line = r["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "sp")
        .unwrap()
        .clone();
    assert_eq!(line["ok"], true, "{line}");
    assert_eq!(line["split"]["tool"], json!({"body": "t"}), "{line}");
    assert_eq!(line["split"]["tool_kind"], "solid", "{line}");
    let sides = line["split"]["sides"].as_array().unwrap();
    assert_eq!(sides.len(), 2, "{line}");
    assert_eq!(
        sides[0],
        json!({"side": "behind", "solid": "h", "lumps": 1, "kind": "solid"})
    );
}

#[test]
fn a_mirror_of_a_sheet_is_new_and_an_offset_of_one_a_sheet() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "s", "plane": "xy"}),
    )
    .unwrap();
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [
            {"op": "add", "id": "a", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [10, 0]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}]}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "id": "w", "sketch": "s", "surface": true,
               "extent": {"type": "blind", "length": "20 mm"}}),
    )
    .unwrap();
    // Left out, the operation is new for a sheet.
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "mirror", "id": "m", "solid": "w", "plane": "zx"}),
    )
    .unwrap();
    let shown = call(&mut s, "feature.show", json!({"part": "p", "id": "m"})).unwrap();
    assert_eq!(shown["operation"], "new", "{shown}");
    assert!(shown.get("targets").is_none(), "{shown}");
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "offset", "id": "o", "target": "w", "distance": "2 mm"}),
    )
    .unwrap();
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let solids = r["parts"][0]["solids"].as_array().unwrap();
    for id in ["m", "w"] {
        let b = solids
            .iter()
            .find(|x| x["solid"] == id)
            .unwrap_or_else(|| panic!("{r}"));
        assert_eq!(b["kind"], "sheet", "{b}");
        assert_eq!(b["ok"], true, "{b}");
    }
}

#[test]
fn mirrors_and_splits_through_the_protocol() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f)
    };
    add(
        &mut s,
        json!({"type": "box", "id": "half", "params": {"x": 10, "y": 4, "z": 2}}),
    )
    .unwrap();
    // Left out, a mirror joins its source.
    let v = add(
        &mut s,
        json!({"type": "mirror", "id": "m", "solid": "half", "plane": "yz"}),
    )
    .unwrap();
    assert_eq!(
        (&v["feature"]["operation"], &v["feature"]["targets"]),
        (&json!("join"), &json!(["half"]))
    );
    let f = call(&mut s, "feature.show", json!({"part": "p", "id": "m"})).unwrap();
    assert_eq!(f["plane"], "yz");
    // Its rebuild report says where the plane is and what the copy did.
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let m = &r["parts"][0]["features"][1];
    assert_eq!(m["ok"], true, "{m}");
    assert_eq!(m["mirror"]["plane"]["normal"], json!([1.0, 0.0, 0.0]));
    // A new copy about zx, as a solid of its own.
    add(
        &mut s,
        json!({"type": "mirror", "id": "c", "solid": "half", "plane": "zx",
                       "operation": "new"}),
    )
    .unwrap();
    let v = call(&mut s, "feature.show", json!({"part": "p", "id": "c"})).unwrap();
    assert_eq!(v["operation"], "new");
    assert!(v.get("targets").is_none());
    // A split by a datum: both sides, each with its lumps.
    add(
        &mut s,
        json!({"type": "plane", "id": "cut", "by": "offset", "from": "yz",
                       "distance": "-2 mm"}),
    )
    .unwrap();
    add(
        &mut s,
        json!({"type": "split", "id": "sp", "target": "half", "plane": "p/cut"}),
    )
    .unwrap();
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let sp = r["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "sp")
        .unwrap()
        .clone();
    assert_eq!(sp["ok"], true, "{sp}");
    assert_eq!(sp["solids"], json!(["half", "sp"]));
    assert_eq!(
        sp["split"]["sides"],
        json!([{"side": "behind", "solid": "half", "lumps": 1, "kind": "solid"},
               {"side": "front", "solid": "sp", "lumps": 1, "kind": "solid"}])
    );
    // Refusals at write time: a plane that isn't one, a solid that isn't.
    let e = add(
        &mut s,
        json!({"type": "split", "id": "bad", "target": "half", "plane": "z"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["role"].as_str()),
        (Code::ReferenceWrongKind, Some("plane"))
    );
    let e = add(
        &mut s,
        json!({"type": "mirror", "id": "bad", "solid": "cut", "plane": "yz"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceWrongKind, "{e}");
    // Keeping one side while something reads the side in front.
    add(
        &mut s,
        json!({"type": "box", "id": "on", "operation": "join", "targets": ["sp"],
                       "params": {"x": 1, "y": 1, "z": 1}, "allow_no_effect": true}),
    )
    .unwrap();
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "sp", "keep": "behind"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::HasDependents, "{e}");
    // Edited: flipped; and a mirror cut from another solid.
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "sp", "flip": true}),
    )
    .unwrap();
    let v = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "c", "operation": "cut",
                                                "targets": ["half"], "allow_no_effect": true}),
    )
    .unwrap();
    assert_eq!(v["feature"]["targets"], json!(["half"]));
}

/// Each face of `feature`'s body, as `p/<feature>/<name>`.
fn inspect_faces(s: &mut Session, feature: &str) -> Vec<Value> {
    let v = call(s, "inspect", json!({"part": "p", "feature": feature})).unwrap();
    v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| json!(format!("p/{feature}/{}", f["name"].as_str().unwrap())))
        .collect()
}

#[test]
fn sews_and_thickens_of_solids_are_refused_in_a_part_of_solids() {
    let (_dir, mut s) = fresh();
    let must = |s: &mut Session, m: &str, v: Value| call(s, m, v).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    for (id, at) in [("a", 0), ("b", 20)] {
        must(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": id,
            "params": {"x": 10, "y": 10, "z": 10}, "placement": {"origin": [at, 0, 0]}}),
        );
    }
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sew", "sheets": ["a", "b"]}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["wanted"].as_str()),
        (Code::WrongBodyKind, Some("sheet")),
        "{e}"
    );
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "thicken", "sheet": "a", "front": "1 mm"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["role"].as_str()),
        (Code::WrongBodyKind, Some("from")),
        "{e}"
    );
    // Nothing was written.
    let v = call(&mut s, "feature.list", json!({"part": "p"})).unwrap();
    assert_eq!(v["features"].as_array().map(Vec::len), Some(2), "{v}");
}

#[test]
fn sews_and_thickens_are_refused_when_written() {
    let (_dir, mut s) = fresh();
    let must = |s: &mut Session, m: &str, v: Value| call(s, m, v).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b",
        "params": {"x": 10, "y": 10, "z": 10}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "c",
        "params": {"x": 1, "y": 1, "z": 1}, "placement": {"origin": [20, 0, 0]}}),
    );
    let faces = inspect_faces(&mut s, "b");
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extract", "id": "x",
        "faces": [faces[0].clone()]}),
    );
    // A sew of a solid: wrong_body_kind, naming it.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sew",
        "sheets": ["x", "c"]}),
    )
    .unwrap_err();
    assert_eq!(
        (
            e.code,
            e.details["solid"].as_str(),
            e.details["wanted"].as_str()
        ),
        (Code::WrongBodyKind, Some("c"), Some("sheet")),
        "{e}"
    );
    // A thicken of a solid by name: wrong_body_kind too.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "thicken",
        "sheet": "c", "front": "1 mm"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["role"].as_str()),
        (Code::WrongBodyKind, Some("from")),
        "{e}"
    );
    // A thicken whose group names a face it doesn't thicken.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "thicken",
        "from_faces": [faces[0].clone()], "front": "1 mm",
        "face_sides": [{"front": "2 mm", "back": "0", "faces": [faces[1].clone()]}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam, "{e}");
    // After a thicken consumes x, nothing acts on it.
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extract", "id": "y",
        "faces": [faces[1].clone()]}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "thicken", "id": "t",
        "sheet": "x", "front": "1 mm"}),
    );
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sew",
        "sheets": ["x", "y"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::BodyConsumed, "{e}");
}

#[test]
fn fills_and_extracts_through_the_protocol() {
    let (_dir, mut s) = fresh();
    let must = |s: &mut Session, m: &str, v: Value| call(s, m, v).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b",
        "params": {"x": 10, "y": 10, "z": 10}}),
    );
    let b = inspect_faces(&mut s, "b");
    let x = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extract", "id": "x",
        "faces": [b[0].clone()]}),
    );
    assert_eq!(x["feature"]["type"], "extract", "{x}");
    // A face of another body beside it is targets_mixed.
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "c",
        "params": {"x": 1, "y": 1, "z": 1}, "placement": {"origin": [20, 0, 0]}}),
    );
    let c = inspect_faces(&mut s, "c");
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extract",
        "faces": [b[0].clone(), c[0].clone()]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::TargetsMixed, "{e}");
    // A fill's sides as text; its tolerance and angle written with defaults.
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "s", "plane": "xy"}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [
        {"op": "add", "id": "p1", "type": "point", "at": [0, 0]},
        {"op": "add", "id": "p2", "type": "point", "at": [10, 0]},
        {"op": "add", "id": "p3", "type": "point", "at": [0, 10]},
        {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
        {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
        {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p1"}]}),
    );
    let f = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "fill", "id": "f",
        "sides": [{"curve": "p/s/l1"}, {"curve": "p/s/l2"}, {"curve": "p/s/l3"}]}),
    );
    assert_eq!(f["feature"]["tolerance"]["value"], "0.001 mm", "{f}");
    // An edge side that names a face is refused when written.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "fill",
        "sides": [{"edge": b[0].clone()}, {"curve": "p/s/l2"}, {"curve": "p/s/l3"}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceWrongKind, "{e}");
}

#[test]
fn surface_sweeps_and_planars_are_written_by_feature_add() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "s", "plane": "xy"}),
    )
    .unwrap();
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [
            {"op": "add", "id": "a", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "b", "type": "point", "at": [10, 0]},
            {"op": "add", "id": "l1", "type": "line", "start": "a", "end": "b"}]}),
    )
    .unwrap();
    let v = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "id": "w", "sketch": "s", "surface": true,
               "extent": {"type": "blind", "length": "5 mm"}}),
    )
    .unwrap();
    assert_eq!(v["feature"]["surface"], true, "{v}");
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "sketch": "s", "surface": true,
               "operation": "join", "targets": ["w"],
               "extent": {"type": "blind", "length": "5 mm"}}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["pointer"].as_str()),
        (Code::InvalidParam, Some("/operation")),
        "{e}"
    );
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "planar", "sketch": "s"}),
    )
    .unwrap_err();
    assert_eq!(e.details["reason"], "open_profile", "{e}");
    let v = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "w", "surface": false}),
    );
    // An open line makes no solid: back from a surface, the extrude
    // is refused or fails, never written as a surface.
    if let Ok(v) = v {
        assert!(v["feature"].get("surface").is_none(), "{v}");
    }
}

#[test]
fn reports_and_inspect_say_what_kind_each_body_is() {
    let (_dir, mut s, _) = crate::sketch::tests::with_box();
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let solid = &r["parts"][0]["solids"][0];
    assert_eq!(solid["kind"], "solid", "{r}");
    assert!(solid.get("boundaries").is_none(), "{r}");
    let i = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    let body = &i["bodies"][0];
    assert_eq!(body["kind"], "solid", "{i}");
    let edges = body["edges"].as_array().unwrap();
    assert!(!edges.is_empty(), "{i}");
    assert!(edges.iter().all(|e| e.get("laminar").is_none()), "{i}");
}

#[test]
fn datums_are_cut_along_looked_at_hidden_and_inspected() {
    let (_dir, mut s, _) = with_datums();
    // A section on the datum plane, 8 mm up.
    let arg = crate::section::PlaneArg {
        plane: Some("p/d1".into()),
        ..Default::default()
    };
    let cut = arg.resolve(&mut s, "/planes/0").unwrap();
    assert_eq!((cut.origin_m[2], cut.normal), (0.008, [0.0, 0.0, 1.0]));
    let axis = crate::section::PlaneArg {
        plane: Some("p/a1".into()),
        ..Default::default()
    };
    assert_eq!(
        axis.resolve(&mut s, "/planes/0").unwrap_err().code,
        Code::InvalidParam
    );
    // Looking normal to it looks down; along the axis, along y.
    let (dir_d, _) = normal_to_face(&mut s, "p/d1").unwrap();
    assert_eq!(dir_d.map(f64::abs), [0.0, 0.0, 1.0]);
    let (dir_a, _) = normal_to_face(&mut s, "p/a1").unwrap();
    assert_eq!(dir_a.map(f64::abs), [0.0, 1.0, 0.0]);
    assert!(normal_to_face(&mut s, "p/q1").is_err());
    // Datums are leaves of the hidden set, as solids are, and a
    // highlight resolves one.
    assert_eq!(crate::visibility::reach(&mut s, "p/d1").unwrap(), ["p/d1"]);
    let all = crate::visibility::reach(&mut s, "p").unwrap();
    assert_eq!(all, ["p/b", "p/d1", "p/a1", "p/q1"]);
    let r = crate::entity::EntityRef::parse("p/d1").unwrap();
    assert_eq!(
        r.resolve(&mut s).unwrap(),
        crate::entity::Target::Datum("plane")
    );
    // Inspect gives a datum's geometry, and the model lists them.
    let v = call(&mut s, "inspect", json!({"part": "p", "feature": "a1"})).unwrap();
    assert_eq!(v["datum"]["datum"]["direction"], json!([0.0, 1.0, 0.0]));
    let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    assert_eq!(v["datums"].as_array().unwrap().len(), 3, "{v}");
}

#[test]
fn datums_are_measured_in_closed_form() {
    let (_dir, mut s, top) = with_datums();
    // One datum measures as itself; two, and a datum and a face, in
    // closed form.
    let m = call(&mut s, "measure", json!({"entities": ["p/q1"]})).unwrap();
    assert_eq!(m["kind"], "datum point");
    let m = call(&mut s, "measure", json!({"entities": ["p/q1", "p/d1"]})).unwrap();
    assert_eq!(m["distance"]["m"], 0.005);
    assert_eq!(m["distance"]["exact"], true);
    let m = call(&mut s, "measure", json!({"entities": ["p/a1", top]})).unwrap();
    assert_eq!(m["distance"]["m"], 0.005);
    assert_eq!(m["angle"]["value"], "0 deg", "{m}");
    let e = call(&mut s, "measure", json!({"entities": ["p/d1", "p/b"]})).unwrap_err();
    assert_eq!(e.details["reason"], "datum_against_body");
}

#[test]
fn paths_are_hidden_highlighted_inspected_and_measured() {
    let (_dir, mut s) = with_helix();
    // Leaves of the hidden set, as datums are, and highlighted alike.
    assert_eq!(crate::visibility::reach(&mut s, "p/h").unwrap(), ["p/h"]);
    let all = crate::visibility::reach(&mut s, "p").unwrap();
    assert_eq!(all, ["p/b", "p/h", "p/w"]);
    let r = crate::entity::EntityRef::parse("p/w").unwrap();
    assert_eq!(
        r.resolve(&mut s).unwrap(),
        crate::entity::Target::Datum("path")
    );
    // Inspect gives a helix's numbers, and the model lists both.
    let v = call(&mut s, "inspect", json!({"part": "p", "feature": "h"})).unwrap();
    assert_eq!(v["helix"]["helix"]["helix"]["turns"], 10.0, "{v}");
    let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    assert_eq!(v["paths"].as_array().unwrap().len(), 2, "{v}");
    assert!(v.get("datums").is_none());
    // Measured alone, a path is its length, certified.
    let m = call(&mut s, "measure", json!({"entities": ["p/w"]})).unwrap();
    assert_eq!(m["kind"], "path");
    let want = 10.0
        * (0.002f64 * 0.002 + 0.016 * 0.016 * core::f64::consts::PI * core::f64::consts::PI).sqrt();
    let got = m["length"]["m"].as_f64().unwrap();
    let bound = m["length"]["bound_m"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6 + bound, "{m}");
    assert_eq!(m["segments"], 1);
    let m = call(&mut s, "measure", json!({"entities": ["p/h"]})).unwrap();
    assert_eq!(m["kind"], "helix");
    assert_eq!(m["turns"], 10.0);
    let e = call(&mut s, "measure", json!({"entities": ["p/w", "p/b"]})).unwrap_err();
    assert_eq!(e.details["reason"], "path_against_entity");
}

#[test]
fn renders_draw_annotations_only_when_asked() {
    use crate::render::ANNOTATION;
    let (dir, mut s, face) = crate::annotation::tests::plate();
    crate::annotation::tests::put(
        &mut s,
        &crate::annotation::tests::comment(
            "aaaaaaaaaa",
            vec![crate::annotation::Pin::Entity {
                reference: face,
                point_m: Some([0.0, 0.0, 0.005]),
            }],
        ),
    );
    drop(s);
    let count = |annotations: bool| {
        let mut p = json!({"part": "plate", "view": "iso", "width": 200, "height": 150});
        if annotations {
            p["annotations"] = json!(true);
        }
        let px = ANNOTATION.map(|x| (x * 255.0 + 0.5) as u8);
        let s = Session::open(dir.path()).unwrap();
        render_pixels(dir.path(), s, p)
            .into_iter()
            .filter(|p| *p == px)
            .count()
    };
    assert_eq!(count(false), 0, "only when asked");
    assert!(count(true) > 5, "the pin's marker is drawn");
}

#[test]
fn renders_draw_datums_unless_told_not_to() {
    use crate::render::{DATUM, NOTE};
    let (dir, s, _) = with_datums();
    let count = |params: Value, c: crate::render::Rgb| {
        let px = c.map(|x| (x * 255.0 + 0.5) as u8);
        let s = Session::open(dir.path()).unwrap();
        render_pixels(dir.path(), s, params)
            .into_iter()
            .filter(|p| *p == px)
            .count()
    };
    let base = json!({"part": "p", "view": "front", "width": 160, "height": 120});
    assert!(count(base.clone(), DATUM) > 20);
    let mut off = base.clone();
    off["datums"] = json!(false);
    assert_eq!(count(off, DATUM), 0);
    // A highlighted datum takes its highlight's colour.
    let mut lit = base;
    lit["highlight"] = json!(["p/a1"]);
    assert!(count(lit, NOTE) > 5);
    drop(s);
}

#[test]
fn renders_draw_paths_and_helices_unless_told_not_to() {
    use crate::render::{NOTE, PATH};
    let (dir, s) = with_helix();
    let count = |params: Value, c: crate::render::Rgb| {
        let px = c.map(|x| (x * 255.0 + 0.5) as u8);
        let s = Session::open(dir.path()).unwrap();
        render_pixels(dir.path(), s, params)
            .into_iter()
            .filter(|p| *p == px)
            .count()
    };
    let base = json!({"part": "p", "view": "front", "width": 160, "height": 120});
    assert!(count(base.clone(), PATH) > 50);
    let mut off = base.clone();
    off["datums"] = json!(false);
    assert_eq!(count(off, PATH), 0);
    let mut hidden = base.clone();
    hidden["hidden"] = json!(["p/h", "p/w"]);
    assert_eq!(count(hidden, PATH), 0);
    let mut lit = base;
    lit["highlight"] = json!(["p/w"]);
    assert!(count(lit, NOTE) > 50);
    drop(s);
}

#[test]
fn render_leaves_out_the_sketches_features_consume() {
    // #1641: a check render shows the part, not the profile it was made from.
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "used"}),
    )
    .unwrap();
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "used", "ops": [
            {"op": "add", "type": "point", "at": [0, 0]},
            {"op": "add", "type": "circle", "center": "p1", "r": "5 mm"}]}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "id": "e", "sketch": "used",
               "extent": {"type": "blind", "length": "4 mm"}}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "free", "placement": {"origin": [30, 0, 0]}}),
    )
    .unwrap();
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "free", "ops": [{"op": "add", "type": "point", "at": [0, 0]}]}),
    )
    .unwrap();
    let camera = crate::view::Camera {
        eye: [0.1, -0.1, 0.1],
        target: [0.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        projection: crate::view::Projection::Orthographic { height: 0.1 },
    };
    let mut drawn = |sketches: Option<bool>| -> Vec<String> {
        let mut ask = RenderAsk::pick("p", camera.clone(), Vec::new(), Default::default());
        ask.sketches = crate::scene::Sketches::from(sketches);
        crate::scene::drawn_sketches(&mut s, &ask).unwrap()
    };
    assert_eq!(drawn(None), ["free"]);
    assert_eq!(drawn(Some(true)), ["used", "free"]);
    assert!(drawn(Some(false)).is_empty());
}

#[test]
fn renders_draw_sketches() {
    use crate::render::{NOTE, SKETCH_WELL};
    let (dir, mut s) = crate::sketch::tests::with_sketch();
    crate::sketch::tests::edit(&mut s, crate::sketch::tests::rectangle_ops()).unwrap();
    let px = |c: crate::render::Rgb| c.map(|x| (x * 255.0 + 0.5) as u8);
    let count = |params: Value, c: [u8; 3]| {
        let s = Session::open(dir.path()).unwrap();
        render_pixels(dir.path(), s, params)
            .into_iter()
            .filter(|p| *p == c)
            .count()
    };
    let base = json!({"view": "top", "width": 120, "height": 90});
    // Fully defined: drawn in the well-defined colour.
    assert!(count(base.clone(), px(SKETCH_WELL)) > 50);
    let mut off = base.clone();
    off["sketches"] = json!(false);
    assert_eq!(count(off, px(SKETCH_WELL)), 0);
    // A highlighted sketch entity takes its highlight's colour.
    let mut lit = base;
    lit["highlight"] = json!(["p/s/l1"]);
    assert!(count(lit, px(NOTE)) > 20);
    drop(s);
}

/// 55.C: a sketch's text is drawn in its anchor's state colour, in the
/// highlight's when chosen, and dashed (fewer pixels) when construction.
#[test]
fn renders_draw_sketch_text() {
    use crate::render::{NOTE, SKETCH_WELL};
    let (dir, mut s) = crate::sketch::tests::with_sketch();
    crate::sketch::tests::edit(
        &mut s,
        json!([{"op": "add", "type": "text", "text": "HI", "height": "8 mm", "at": [0, 0]},
               {"op": "add", "type": "fix", "a": "p1"}]),
    )
    .unwrap();
    let px = |c: crate::render::Rgb| c.map(|x| (x * 255.0 + 0.5) as u8);
    let count = |params: Value, c: [u8; 3]| {
        let s = Session::open(dir.path()).unwrap();
        render_pixels(dir.path(), s, params)
            .into_iter()
            .filter(|p| *p == c)
            .count()
    };
    let base = json!({"view": "top", "width": 120, "height": 90});
    let solid = count(base.clone(), px(SKETCH_WELL));
    assert!(solid > 50, "{solid}");
    let mut off = base.clone();
    off["sketches"] = json!(false);
    assert_eq!(count(off, px(SKETCH_WELL)), 0);
    let mut lit = base.clone();
    lit["highlight"] = json!(["p/s/t1"]);
    assert!(count(lit, px(NOTE)) > 20);
    crate::sketch::tests::edit(
        &mut s,
        json!([{"op": "set", "id": "t1", "construction": true}]),
    )
    .unwrap();
    let dashed = count(base, px(SKETCH_WELL));
    assert!(0 < dashed && dashed < solid, "{dashed} of {solid}");
    drop(s);
}

#[test]
fn init_once() {
    let dir = tempfile::tempdir().unwrap();
    let r = init(dir.path(), Some(Unit::In)).unwrap();
    assert_eq!(r["default_unit"], "in");
    assert_eq!(
        init(dir.path(), None).unwrap_err().code,
        Code::ProjectExists
    );
    let mut s = Session::open(dir.path()).unwrap();
    let e = call(&mut s, "project.init", json!({})).unwrap_err();
    assert_eq!(e.code, Code::ProjectExists);
}

#[test]
fn parts() {
    let (_dir, mut s) = fresh();
    let r = call(&mut s, "part.create", json!({"part": "bracket"})).unwrap();
    assert_eq!(r["part"], "bracket");
    let rev = r["revision"].as_str().unwrap().to_owned();
    let e = call(&mut s, "part.create", json!({"part": "bracket"})).unwrap_err();
    assert_eq!(e.code, Code::DuplicateId);
    let e = call(&mut s, "part.create", json!({"part": "Bracket"})).unwrap_err();
    assert_eq!(e.code, Code::InvalidId);
    let list = call(&mut s, "part.list", json!({})).unwrap();
    assert_eq!(
        list["parts"],
        json!([{"part": "bracket", "kind": "part", "features": 0, "revision": rev}])
    );
    assert_eq!(list["model"], json!(["bracket"]));
    // Once built, a part's summary: its hash and failures.
    let built = call(&mut s, "rebuild", json!({"part": "bracket"})).unwrap();
    let list = call(&mut s, "part.list", json!({})).unwrap();
    assert_eq!(list["parts"][0]["hash"], built["parts"][0]["hash"]);
    assert_eq!(list["parts"][0]["failed"], 0);
    let info = call(&mut s, "project.info", json!({})).unwrap();
    assert_eq!(info["parts"], json!(["bracket"]));
    assert_eq!(info["default_unit"], "mm");
    let e = call(
        &mut s,
        "part.delete",
        json!({"part": "bracket", "expected_revision": "nope"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["actual"].as_str()),
        (Code::Conflict, Some(rev.as_str()))
    );
    call(
        &mut s,
        "part.delete",
        json!({"part": "bracket", "expected_revision": rev}),
    )
    .unwrap();
    let e = call(&mut s, "part.delete", json!({"part": "bracket"})).unwrap_err();
    assert_eq!(e.code, Code::NotFound);
}

/// A part deleted is gone from the next answer though the watch keeps
/// no event, as when FSEvents hands the marker's event over before the
/// folder's (issue #263).
#[test]
fn a_deleted_part_is_gone_without_file_events() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path(), None).unwrap();
    let root = dir.path().canonicalize().unwrap();
    let marks = tempfile::tempdir().unwrap();
    let watch = ryu_session::fresh::Watch::start(&root, &marks.path().join("m"), |_| false);
    let mut s = Session::open(&root).unwrap().watched(watch);
    let listed = |s: &mut Session| -> Vec<Value> {
        let list = call(s, "part.list", json!({})).unwrap();
        list["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["part"].clone())
            .collect()
    };
    assert!(listed(&mut s).is_empty());
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    assert_eq!(listed(&mut s), [json!("p")]);
    call(&mut s, "part.delete", json!({"part": "p"})).unwrap();
    assert!(listed(&mut s).is_empty());
    let w = s.watch_status().unwrap();
    assert_eq!(w["watching"], true, "{w}");
}

/// #1373: another process's write just before a request, which the
/// watch never names (as FSEvents may hand it over after the request's
/// marker), is what undo puts back: the write records the disk's bytes as
/// it found them, not the session's stale ones.
#[test]
fn undo_puts_back_an_outside_write_the_watch_missed() {
    let dir = tempfile::tempdir().unwrap();
    init(dir.path(), None).unwrap();
    let root = dir.path().canonicalize().unwrap();
    let marks = tempfile::tempdir().unwrap();
    // Every event dropped: only this process's own writes are named.
    let watch = ryu_session::fresh::Watch::start(&root, &marks.path().join("m"), |_| false);
    let mut s = Session::open(&root).unwrap().watched(watch);
    let mut live = Live::new();
    let radius = |s: &mut Session| {
        call(s, "feature.show", json!({"part": "p", "id": "s"}))
            .map(|v| v["params"]["radius"]["value"].clone())
            .unwrap()
    };
    call_live(&mut s, &mut live, None, "part.create", json!({"part": "p"})).unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 1}}),
    )
    .unwrap();
    assert_eq!(radius(&mut s), "1 mm");
    // Another process sets the radius to 5 mm (a plain write: no note of
    // this process's), and no event names it.
    let path = root.join("parts/p/features/s.json");
    let text = fs::read_to_string(&path).unwrap();
    let outside = text.replace("\"1 mm\"", "\"5 mm\"");
    assert_ne!(outside, text);
    fs::write(&path, &outside).unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.edit",
        json!({"part": "p", "id": "s", "params": {"radius": 2}}),
    )
    .unwrap();
    assert_eq!(radius(&mut s), "2 mm");
    // Undone: the 5 mm the disk held, not the 1 mm the session last saw.
    call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    assert_eq!(radius(&mut s), "5 mm");
}

#[test]
fn assemblies_are_parts_of_their_own_kind() {
    let (dir, mut s) = fresh();
    let r = call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    assert_eq!(r["kind"], "assembly");
    let text = fs::read_to_string(dir.path().join("parts/frame/part.json")).unwrap();
    assert!(text.contains("\"part_kind\": \"assembly\""), "{text}");
    assert!(text.contains("\"format\": 2"), "{text}");
    let list = call(&mut s, "part.list", json!({})).unwrap();
    assert_eq!(list["parts"][0]["kind"], "assembly");
    let e = call(
        &mut s,
        "part.create",
        json!({"part": "x", "kind": "drawing"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert!(!dir.path().join("parts/x").exists());
}

fn ids(v: &Value) -> Vec<&str> {
    v["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect()
}

#[test]
fn add_list_show() {
    let (dir, mut s) = with_part();
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "params": {"radius": 5, "height": "2 in"},
               "placement": {"origin": [0, 0, "1 m"]}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["id"], "cylinder-1");
    assert_eq!(
        r["feature"]["params"]["radius"],
        json!({"value": "5 mm", "m": 0.005})
    );
    assert_eq!(
        r["feature"]["placement"]["origin"][2],
        json!({"value": "1 m", "m": 1.0})
    );
    call(&mut s, "feature.add", json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "ball", "first": true})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "after": "ball"}),
    )
    .unwrap();
    let list = call(&mut s, "feature.list", json!({"part": "p"})).unwrap();
    assert_eq!(ids(&list), ["ball", "sphere-1", "cylinder-1"]);
    let show = call(&mut s, "feature.show", json!({"part": "p", "id": "ball"})).unwrap();
    assert_eq!(show["type"], "sphere");
    let list = call(&mut s, "part.list", json!({})).unwrap();
    assert_eq!(show["revision"], list["parts"][0]["revision"]);
    // The file on disk is canonical and explicit.
    let text = fs::read_to_string(dir.path().join("parts/p/features/cylinder-1.json")).unwrap();
    assert!(crate::doc::canonical::is_canonical(&text));
    assert!(text.contains("\"5 mm\""));
}

#[test]
fn a_primitives_radius_may_come_as_the_radius_field() {
    let (_dir, mut s) = with_part();
    // `ryucad feature add p cylinder --radius 2 --param height=3`.
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "radius": "2", "params": {"height": 3}}),
    )
    .unwrap();
    assert_eq!(
        r["feature"]["params"]["radius"],
        json!({"value": "2 mm", "m": 0.002})
    );
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "cylinder-1", "radius": "4 mm"}),
    )
    .unwrap();
    let show = call(
        &mut s,
        "feature.show",
        json!({"part": "p", "id": "cylinder-1"}),
    )
    .unwrap();
    assert_eq!(show["params"]["radius"]["value"], "4 mm");
    // Both at once is one too many.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "radius": 1, "params": {"radius": 1}}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(e.details["param"], "radius");
    // A box has no radius, and the refusal says where its sizes go.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "radius": 1, "params": {"x": 1, "y": 1, "z": 1}}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(e.details["param"], "radius");
    assert!(
        e.message.contains("(x, y, z)") && e.message.contains("--param NAME=QUANTITY"),
        "{}",
        e.message
    );
}

#[test]
fn add_refuses_bad_input_before_writing() {
    let (dir, mut s) = with_part();
    for (params, code) in [
        (
            json!({"part": "p", "type": "prism"}),
            Code::UnknownFeatureType,
        ),
        (
            json!({"part": "p", "type": "sphere", "params": {}}),
            Code::InvalidParam,
        ),
        (
            json!({"part": "p", "type": "sphere", "params": {"radius": "1 parsec"}}),
            Code::InvalidQuantity,
        ),
        (
            json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "placement": {"z": [0, 0, 0]}}),
            Code::InvalidPlacement,
        ),
        (
            json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "after": "ghost"}),
            Code::NotFound,
        ),
        (
            json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "after": "x", "first": true}),
            Code::Usage,
        ),
        (
            json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "Bad"}),
            Code::InvalidId,
        ),
        (
            json!({"part": "q", "type": "sphere", "params": {"radius": 1}}),
            Code::NotFound,
        ),
    ] {
        let e = call(&mut s, "feature.add", params.clone()).unwrap_err();
        assert_eq!(e.code, code, "{params}");
    }
    assert_eq!(fs::read_dir(dir.path().join("parts/p")).unwrap().count(), 1);
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "a"}),
    )
    .unwrap();
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "a"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::DuplicateId);
}

#[test]
fn x_follows_z_when_left_out() {
    let (_dir, mut s) = with_part();
    let r = call(&mut s, "feature.add", json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "placement": {"z": [-2, 0, 0]}})).unwrap();
    assert_eq!(r["feature"]["placement"]["x"], json!([0, 1, 0]));
    let r = call(&mut s, "feature.add", json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "placement": {"z": [0, 1, 0]}})).unwrap();
    assert_eq!(r["feature"]["placement"]["x"], json!([1, 0, 0]));
    // Given explicitly, a parallel x is still refused.
    let e = call(&mut s, "feature.add", json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "placement": {"z": [1, 0, 0], "x": [3, 0, 0]}})).unwrap_err();
    assert_eq!(e.code, Code::InvalidPlacement);
}

#[test]
fn edit_merges() {
    let (_dir, mut s) = with_part();
    call(&mut s, "feature.add", json!({"part": "p", "type": "cone", "params": {"radius": 5, "height": 9, "top_radius": 2}, "id": "c"})).unwrap();
    let r = call(&mut s, "feature.edit", json!({"part": "p", "id": "c", "params": {"height": "1 cm", "top_radius": null}, "placement": {"x": [0, 1, 0]}})).unwrap();
    let f = &r["feature"];
    assert_eq!(f["params"]["height"]["value"], "1 cm");
    assert_eq!(f["params"]["radius"]["value"], "5 mm");
    assert!(f["params"].get("top_radius").is_none());
    assert_eq!(f["placement"]["x"], json!([0, 1, 0]));
    assert_eq!(f["placement"]["z"], json!([0, 0, 1]));
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "c", "params": {"radius": null}}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
}

#[test]
fn move_and_delete() {
    let (dir, mut s) = with_part();
    for id in ["a", "b", "c"] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": id}),
        )
        .unwrap();
    }
    let r = call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "a", "after": "c"}),
    )
    .unwrap();
    assert_eq!(r["features"], json!(["b", "c", "a"]));
    let r = call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "a", "first": true}),
    )
    .unwrap();
    assert_eq!(r["features"], json!(["a", "b", "c"]));
    for bad in [
        json!({"part": "p", "id": "a"}),
        json!({"part": "p", "id": "a", "after": "a"}),
    ] {
        assert_eq!(
            call(&mut s, "feature.move", bad).unwrap_err().code,
            Code::Usage
        );
    }
    call(&mut s, "feature.delete", json!({"part": "p", "id": "b"})).unwrap();
    let list = call(&mut s, "feature.list", json!({"part": "p"})).unwrap();
    assert_eq!(ids(&list), ["a", "c"]);
    assert!(!dir.path().join("parts/p/features/b.json").exists());
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "b"})).unwrap_err();
    assert_eq!(e.code, Code::NotFound);
}

#[test]
fn writes_check_the_revision() {
    let (dir, mut s) = with_part();
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "a"}),
    )
    .unwrap();
    let rev = r["revision"].as_str().unwrap().to_owned();
    // Someone else edits the feature on disk.
    let path = dir.path().join("parts/p/features/a.json");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("\"1 mm\"", "\"2 mm\"");
    fs::write(&path, text).unwrap();
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "a", "params": {"radius": 3}, "expected_revision": rev}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::Conflict);
    let show = call(&mut s, "feature.show", json!({"part": "p", "id": "a"})).unwrap();
    assert_eq!(show["params"]["radius"]["value"], "2 mm");
}

#[test]
fn broken_features_are_listed_with_their_error() {
    let (dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "a"}),
    )
    .unwrap();
    fs::write(dir.path().join("parts/p/features/a.json"), "{").unwrap();
    fs::write(dir.path().join("parts/p/features/z.json"), "{}").unwrap();
    let list = call(&mut s, "feature.list", json!({"part": "p"})).unwrap();
    assert_eq!(list["features"][0]["ok"], false);
    assert_eq!(list["features"][0]["error"]["code"], "invalid_json");
    assert_eq!(list["orphans"], json!(["z"]));
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "a", "params": {}}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidJson);
}

#[test]
fn features_that_fail_to_build_are_listed_failed() {
    // Issue #123: a file that loads but doesn't build was listed ok.
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let unit = |id: &str, x: i32| {
        json!({"part": "p", "type": "box", "id": id, "params": {"x": 10, "y": 10, "z": 10},
               "placement": {"origin": [x, 0, 0]}})
    };
    call(&mut s, "feature.add", unit("a", 0)).unwrap();
    // A cut that leaves nothing of the box: its file loads, but it
    // fails to build. (A cut that misses builds since #816.)
    let cut = json!({"part": "p", "type": "box", "id": "c", "operation": "cut",
                     "params": {"x": 20, "y": 20, "z": 20},
                     "placement": {"origin": [-5, -5, -5]}});
    call(&mut s, "feature.add", cut).unwrap();
    // One after it on the same solid is blocked by it.
    let mut d = unit("d", 5);
    d["operation"] = json!("cut");
    call(&mut s, "feature.add", d).unwrap();
    let list = call(&mut s, "feature.list", json!({"part": "p"})).unwrap();
    let f = &list["features"];
    assert_eq!(f[0]["ok"], true);
    assert_eq!(f[1]["ok"], false);
    assert_eq!(f[1]["error"]["code"], "body_emptied");
    assert!(f[1].get("blocked").is_none());
    assert_eq!(f[2]["ok"], false);
    assert_eq!(f[2]["blocked"], true);
    // Moved onto the box, it builds.
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "c", "placement": {"origin": [5, 5, 0]}}),
    )
    .unwrap();
    let list = call(&mut s, "feature.list", json!({"part": "p"})).unwrap();
    assert!(
        list["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["ok"] == true)
    );
}

#[test]
fn operations_through_the_protocol() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f)
    };
    let unit = |id: &str, x: i32| {
        json!({"type": "box", "id": id, "params": {"x": 10, "y": 10, "z": 10},
               "placement": {"origin": [x, 0, 0]}})
    };
    add(&mut s, unit("a", 0)).unwrap();
    // With one solid, a cut acts on it; the file says so.
    let mut cut = unit("c", 5);
    cut["operation"] = json!("cut");
    let r = add(&mut s, cut).unwrap();
    assert_eq!(r["feature"]["operation"], "cut");
    assert_eq!(r["feature"]["targets"], json!(["a"]));
    let show = call(&mut s, "feature.show", json!({"part": "p", "id": "c"})).unwrap();
    assert_eq!(show["targets"], json!(["a"]));
    // With two, it must say which.
    add(&mut s, unit("b", 20)).unwrap();
    let mut join = unit("j", 25);
    join["operation"] = json!("join");
    let e = add(&mut s, join.clone()).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(e.details["solids"], json!(["a", "b"]));
    join["targets"] = json!(["b"]);
    add(&mut s, join).unwrap();
    // What isn't a solid, or comes after, is refused.
    let mut bad = unit("x", 0);
    bad["operation"] = json!("cut");
    bad["targets"] = json!(["c"]);
    let e = add(&mut s, bad.clone()).unwrap_err();
    assert_eq!(e.code, Code::ReferenceWrongKind, "{e}");
    assert_eq!(e.details["solids"], json!(["a"]));
    bad["targets"] = json!(["b"]);
    bad["first"] = json!(true);
    assert_eq!(add(&mut s, bad).unwrap_err().code, Code::ReferenceForward);
    // A founder that stops founding leaves what acts on it with nothing.
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "b", "operation": "join", "targets": ["a"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::HasDependents, "{e}");
    assert_eq!(e.details["features"], json!(["j"]));
    // A cut made new again drops its targets.
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "c", "operation": "new"}),
    )
    .unwrap();
    assert!(r["feature"].get("targets").is_none());
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "c", "operation": "cut", "targets": ["a"]}),
    )
    .unwrap();
    // A boolean takes its target as target, or as targets' one entry.
    let r = add(
        &mut s,
        json!({"type": "boolean", "id": "u", "op": "unite", "targets": ["a"],
               "tools": ["b"]}),
    )
    .unwrap();
    assert_eq!(r["feature"]["target"], "a");
    let show = call(&mut s, "feature.show", json!({"part": "p", "id": "u"})).unwrap();
    assert_eq!(show["tools"], json!(["b"]));
    let e = call(&mut s, "rebuild", json!({"part": "p"}));
    assert!(e.is_ok(), "{e:?}");
    // After it, b is the boolean's: nothing acts on it.
    let mut late = unit("late", 22);
    late["operation"] = json!("cut");
    late["targets"] = json!(["b"]);
    let e = add(&mut s, late).unwrap_err();
    assert_eq!(e.code, Code::BodyConsumed, "{e}");
    assert_eq!(e.details["consumed_by"], "u");
    // Nor can the boolean move before what acts on its tools.
    let e = call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "u", "after": "b"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::BodyConsumed, "{e}");
    // Fields a type doesn't take are refused.
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "u", "operation": "cut"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    let e = add(
        &mut s,
        json!({"type": "boolean", "op": "unite", "target": "a",
                               "targets": ["a"], "tools": ["c"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::Usage);
    // A founder others act on can't go.
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "a"})).unwrap_err();
    assert_eq!(e.code, Code::HasDependents);
}

#[test]
fn fillets_and_chamfers_through_the_protocol() {
    use crate::sketch::tests::{edge_between, face_along, vertex_at, with_box};
    let (dir, mut s, body) = with_box();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f)
    };
    let edit = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.edit", f)
    };
    let edge = |a: [f64; 3], b: [f64; 3]| {
        let (a, b) = (vertex_at(&body, a), vertex_at(&body, b));
        format!("p/b/{}", edge_between(&body, &a, &b))
    };
    // The box's vertical edge at its far corner, and its top front edge.
    let up = edge([0.02, 0.01, 0.0], [0.02, 0.01, 0.005]);
    let front = edge([0.0, 0.0, 0.005], [0.02, 0.0, 0.005]);
    let top = format!("p/b/{}", face_along(&body, [0.0, 0.0, 1.0]));
    let r = add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": "1 mm", "edges": [up]}),
    )
    .unwrap();
    assert_eq!(
        r["feature"]["groups"],
        json!([{"radius": {"value": "1 mm", "m": 0.001}, "edges": [up]}])
    );
    // The file keeps the reference as {feature, name}, and no default.
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("parts/p/features/f.json")).unwrap(),
    )
    .unwrap();
    let name = up.rsplit('/').next().unwrap();
    assert_eq!(
        file["groups"][0]["edges"],
        json!([{"feature": "b", "name": name}])
    );
    assert!(file.get("propagate").is_none());
    assert_eq!(file["format"], 3);
    // One group's fields edit it; propagate is written only when false.
    let r = edit(&mut s, json!({"id": "f", "radius": 2, "propagate": false})).unwrap();
    assert_eq!(r["feature"]["groups"][0]["radius"]["value"], "2 mm");
    assert_eq!(r["feature"]["propagate"], false);
    let r = edit(&mut s, json!({"id": "f", "propagate": true})).unwrap();
    assert!(r["feature"].get("propagate").is_none());
    // Several sizes are several groups, given whole.
    let groups = json!([{"radius": "2 mm", "edges": [up]},
                        {"radius": "0.5 mm", "edges": [front]}]);
    let r = edit(&mut s, json!({"id": "f", "groups": groups})).unwrap();
    assert_eq!(r["feature"]["groups"][1]["edges"], json!([front]));
    let e = edit(&mut s, json!({"id": "f", "radius": 3})).unwrap_err();
    assert_eq!(
        (e.code, e.details["param"].as_str()),
        (Code::InvalidParam, Some("groups"))
    );
    let e = edit(&mut s, json!({"id": "f", "radius": 3, "groups": groups})).unwrap_err();
    assert_eq!(e.code, Code::Usage);
    // A chamfer: equal unless it says otherwise; a new form keeps only
    // what it takes.
    // (The left back vertical edge, clear of the fillet: where a chamfer
    // would meet it the kernel has no corner yet.)
    let back = edge([0.0, 0.01, 0.0], [0.0, 0.01, 0.005]);
    let r = add(
        &mut s,
        json!({"type": "chamfer", "id": "c", "d": "0.5 mm", "edges": [back]}),
    )
    .unwrap();
    assert_eq!(r["feature"]["groups"][0]["form"], "equal");
    let r = edit(
        &mut s,
        json!({"id": "c", "form": "distance_angle", "angle": 30, "face": top}),
    )
    .unwrap();
    let g = &r["feature"]["groups"][0];
    assert_eq!(g["d"]["value"], "0.5 mm");
    assert_eq!(g["angle"]["value"], "30 deg");
    assert_eq!(g["face"], top);
    let r = edit(&mut s, json!({"id": "c", "form": "equal", "d": 1})).unwrap();
    assert!(r["feature"]["groups"][0].get("face").is_none());
    call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    // What can't be blended now is refused before anything is written.
    let e = add(
        &mut s,
        json!({"type": "fillet", "radius": 1, "edges": [top]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceWrongKind, "{e}");
    // The fillet took the corner edge: naming it after says so.
    let e = add(
        &mut s,
        json!({"type": "fillet", "radius": 1, "edges": [up]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceUnresolved, "{e}");
    assert_eq!(e.details["removed_by"], "f");
    let e = add(
        &mut s,
        json!({"type": "fillet", "after": "b",
               "groups": [{"radius": 1, "edges": [up]}, {"radius": 2, "edges": [up]}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::EdgeListedTwice, "{e}");
    add(
        &mut s,
        json!({"type": "box", "id": "o", "params": {"x": 1, "y": 1, "z": 1},
               "placement": {"origin": [30, 0, 0]}}),
    )
    .unwrap();
    let other = {
        let o = call(&mut s, "inspect", json!({"part": "p", "feature": "o"})).unwrap();
        let o = &o["bodies"][0];
        let (a, b) = (
            vertex_at(o, [0.03, 0.0, 0.0]),
            vertex_at(o, [0.03, 0.0, 0.001]),
        );
        format!("p/o/{}", edge_between(o, &a, &b))
    };
    let e = add(
        &mut s,
        json!({"type": "fillet", "radius": 0.1, "edges": [front, other]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::TargetsMixed, "{e}");
    // Fields a fillet doesn't take, and a box's founder others round.
    let e = add(
        &mut s,
        json!({"type": "fillet", "radius": 1, "d": 1, "edges": [front]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "b"})).unwrap_err();
    assert_eq!(e.code, Code::HasDependents);
    assert_eq!(e.details["features"], json!(["f", "c"]));
}

#[test]
fn holes_through_the_protocol() {
    use crate::sketch::tests::{edge_between, face_along, vertex_at};
    let (dir, mut s) = crate::hole::tests::drilled();
    let body =
        call(&mut s, "inspect", json!({"part": "p", "feature": "b"})).unwrap()["bodies"][0].clone();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f)
    };
    let edit = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        f["id"] = json!("h");
        call(s, "feature.edit", f)
    };
    // A hole cuts the part's one solid when it names none; the file
    // names it all the same, and writes no defaults.
    let r = add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "s", "points": ["p1"],
               "diameter": 4, "depth": {"blind": 3}}),
    )
    .unwrap();
    let h = &r["feature"];
    assert_eq!(h["targets"], json!(["b"]));
    assert_eq!(h["diameter"], json!({"value": "4 mm", "m": 0.004}));
    assert_eq!(h["depth"], json!({"blind": {"value": "3 mm", "m": 0.003}}));
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("parts/p/features/h.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        (&file["format"], &file["form"], &file["points"]),
        (&json!(3), &json!("simple"), &json!(["p1"]))
    );
    assert!(file.get("bottom").is_none());
    // A counterbore needs its own fields; given in part, it keeps the
    // rest; a new form drops what it doesn't take.
    let e = edit(&mut s, json!({"form": "counterbore"})).unwrap_err();
    assert_eq!(e.details["pointer"], "/counterbore", "{e}");
    let r = edit(
        &mut s,
        json!({"form": "counterbore", "counterbore": {"diameter": 8, "depth": 1}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["counterbore"]["diameter"]["value"], "8 mm");
    let r = edit(&mut s, json!({"counterbore": {"depth": 2}})).unwrap();
    let c = &r["feature"]["counterbore"];
    assert_eq!(
        (&c["diameter"]["value"], &c["depth"]["value"]),
        (&json!("8 mm"), &json!("2 mm"))
    );
    let r = edit(&mut s, json!({"form": "simple"})).unwrap();
    assert!(r["feature"].get("counterbore").is_none());
    // A drill point, then flat again; every free point, then p1 again.
    let r = edit(&mut s, json!({"bottom": {"drill": 118}})).unwrap();
    assert_eq!(r["feature"]["bottom"]["drill"]["value"], "118 deg");
    let r = edit(&mut s, json!({"bottom": "flat", "points": []})).unwrap();
    assert!(r["feature"].get("bottom").is_none() && r["feature"].get("points").is_none());
    // Up to the box's bottom face, given as text and kept as a file
    // holds it.
    let bottom = format!("p/b/{}", face_along(&body, [0.0, 0.0, -1.0]));
    let r = edit(
        &mut s,
        json!({"points": ["p1"], "depth": {"up_to": {"target": bottom, "offset": "-1"}}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["depth"]["up_to"]["target"], bottom);
    assert_eq!(r["feature"]["depth"]["up_to"]["offset"]["value"], "-1 mm");
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("parts/p/features/h.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(file["depth"]["up_to"]["target"]["feature"], "b");
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    assert!(
        r["parts"][0]["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["ok"] == true),
        "{r}"
    );
    // What can be judged now is refused before anything is written.
    let edge = {
        let (a, b) = (
            vertex_at(&body, [0.0, 0.0, 0.0]),
            vertex_at(&body, [0.02, 0.0, 0.0]),
        );
        format!("p/b/{}", edge_between(&body, &a, &b))
    };
    for (f, code) in [
        (
            json!({"depth": {"up_to": {"target": edge}}}),
            Code::ReferenceWrongKind,
        ),
        (json!({"points": ["p9"]}), Code::NotFound),
        (json!({"points": ["l1"]}), Code::ReferenceWrongKind),
        (json!({"sketch": "b"}), Code::ReferenceWrongKind),
        (json!({"radius": 1}), Code::InvalidParam),
    ] {
        let e = edit(&mut s, f.clone()).unwrap_err();
        assert_eq!(e.code, code, "{f}: {e}");
    }
    // What it drills at, and its sketch, stay while it does.
    let e = call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [{"op": "remove", "id": "p1"}]}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, &e.details["features"]),
        (Code::HasDependents, &json!(["h"]))
    );
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "s"})).unwrap_err();
    assert_eq!(e.code, Code::HasDependents);
    // With two solids a hole names its targets.
    add(
        &mut s,
        json!({"type": "box", "id": "o", "params": {"x": 1, "y": 1, "z": 1},
               "placement": {"origin": [30, 0, 0]}}),
    )
    .unwrap();
    let e = add(
        &mut s,
        json!({"type": "hole", "sketch": "s", "diameter": 1, "depth": "through_all"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, &e.details["param"]),
        (Code::InvalidParam, &json!("targets"))
    );
}

#[test]
fn patterns_through_the_protocol() {
    use crate::sketch::tests::{face_along, vertex_at};
    let (dir, mut s) = crate::hole::tests::drilled();
    let body =
        call(&mut s, "inspect", json!({"part": "p", "feature": "b"})).unwrap()["bodies"][0].clone();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f)
    };
    let edit = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        f["id"] = json!("pat");
        call(s, "feature.edit", f)
    };
    let file = |dir: &tempfile::TempDir| -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("parts/p/features/pat.json")).unwrap(),
        )
        .unwrap()
    };
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "s", "points": ["p1"],
               "diameter": 2, "depth": {"blind": 3}}),
    )
    .unwrap();
    // A pattern acts on its seeds' targets when it names none.
    let r = add(
        &mut s,
        json!({"type": "pattern", "id": "pat", "features": ["h"], "direction": "x",
               "spacing": 3, "count": 3}),
    )
    .unwrap();
    let f = &r["feature"];
    assert_eq!(f["targets"], json!(["b"]));
    assert_eq!(f["count"], json!({"value": "3", "n": 3.0}));
    assert_eq!(f["spacing"], json!({"value": "3 mm", "m": 0.003}));
    assert_eq!(
        (&file(&dir)["form"], &file(&dir)["format"]),
        (&json!("linear"), &json!(3))
    );
    // A second direction, a skip, then none of either again.
    let r = edit(
        &mut s,
        json!({"direction2": "y", "spacing2": 3, "count2": 2, "reverse2": true,
               "skip": [[1, 1]]}),
    )
    .unwrap();
    assert_eq!(r["feature"]["skip"], json!([[1, 1]]));
    assert_eq!(r["feature"]["reverse2"], true);
    call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let e = edit(&mut s, json!({"direction2": ""})).unwrap_err();
    assert_eq!(e.details["pointer"], "/skip/0", "{e}");
    let r = edit(&mut s, json!({"direction2": "", "skip": []})).unwrap();
    assert!(r["feature"].get("direction2").is_none() && r["feature"].get("skip").is_none());
    // A new form keeps only what it takes: round the z axis, then a
    // mirror in the box's top face, given as text.
    let r = edit(
        &mut s,
        json!({"form": "circular", "axis": "z", "count": 4, "angle": 90}),
    )
    .unwrap();
    assert!(r["feature"].get("direction").is_none());
    assert_eq!(r["feature"]["angle"]["value"], "90 deg");
    assert_eq!(r["feature"]["features"], json!(["h"]));
    let top = format!("p/b/{}", face_along(&body, [0.0, 0.0, 1.0]));
    // In the top face the mirrored hole cuts nothing: said so (#1944).
    let r = edit(
        &mut s,
        json!({"form": "mirror", "plane": top, "allow_no_effect": true}),
    )
    .unwrap();
    assert_eq!(r["feature"]["plane"], top);
    assert!(r["feature"].get("count").is_none());
    assert_eq!(file(&dir)["plane"]["feature"], "b");
    // Rebuild reports give a pattern's form, for the window's icons.
    fn line<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
        match v {
            Value::Object(o) if o.get("id") == Some(&json!(id)) && o.contains_key("ok") => Some(v),
            Value::Object(o) => o.values().find_map(|x| line(x, id)),
            Value::Array(a) => a.iter().find_map(|x| line(x, id)),
            _ => None,
        }
    }
    // (The mirror cuts nothing, so the rebuild fails: its report is in
    // the refusal.)
    let r = match call(&mut s, "rebuild", json!({"part": "p"})) {
        Ok(r) => r,
        Err(e) => e.details.clone(),
    };
    assert_eq!(line(&r, "pat").unwrap()["form"], "mirror", "{r}");
    assert!(line(&r, "h").unwrap().get("form").is_none());
    // What can be judged now is refused before anything is written.
    let vertex = format!("p/b/{}", vertex_at(&body, [0.0, 0.0, 0.0]));
    for (f, code) in [
        (json!({"features": ["b"]}), Code::ReferenceWrongKind),
        (json!({"plane": vertex}), Code::ReferenceWrongKind),
        (json!({"features": ["nope"]}), Code::NotFound),
        (json!({"radius": 1}), Code::InvalidParam),
        // A bare word that isn't an origin axis is a feature of the
        // part: here, none.
        (
            json!({"form": "linear", "direction": "w", "spacing": 1, "count": 2}),
            Code::NotFound,
        ),
    ] {
        let e = edit(&mut s, f.clone()).unwrap_err();
        assert_eq!(e.code, code, "{f}: {e}");
    }
    // A new pattern whose seed can't give it targets says why (#102).
    for (seed, code) in [("nope", Code::NotFound), ("b", Code::ReferenceWrongKind)] {
        let e = add(
            &mut s,
            json!({"type": "pattern", "id": "bad", "features": [seed], "direction": "x",
                   "spacing": 3, "count": 3}),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, &e.details["seed"], &e.details["pointer"]),
            (code, &json!(seed), &json!("/features/0")),
            "{seed}: {e}"
        );
    }
    // What a form needs and wasn't given is a parameter to give (#98).
    for (f, param) in [
        (json!({"axis": "z", "count": 4}), "angle"),
        (json!({"axis": "z", "angle": 90}), "count"),
        (
            json!({"form": "linear", "spacing": 3, "count": 3}),
            "direction",
        ),
        (json!({"direction": "x", "count": 3}), "spacing"),
        (json!({"form": "mirror"}), "plane"),
    ] {
        let mut f = f;
        f["type"] = json!("pattern");
        f["features"] = json!(["h"]);
        let e = add(&mut s, f.clone()).unwrap_err();
        assert_eq!(
            (e.code, &e.details["param"]),
            (Code::InvalidParam, &json!(param)),
            "{f}: {e}"
        );
    }
    // A new pattern's form, left out, is what its fields say.
    let r = add(
        &mut s,
        json!({"type": "pattern", "id": "turn", "features": ["h"], "axis": "z",
               "count": 2, "angle": 90, "allow_no_effect": true}),
    )
    .unwrap();
    assert_eq!(r["feature"]["form"], "circular");
    call(&mut s, "feature.delete", json!({"part": "p", "id": "turn"})).unwrap();
    // A seed acting elsewhere than the pattern does.
    add(
        &mut s,
        json!({"type": "box", "id": "o", "params": {"x": 1, "y": 1, "z": 1},
               "placement": {"origin": [30, 0, 0]}, "first": true}),
    )
    .unwrap();
    let e = edit(&mut s, json!({"targets": ["o"]})).unwrap_err();
    assert_eq!(
        (e.code, &e.details["pointer"]),
        (Code::InvalidParam, &json!("/targets"))
    );
    // Its seeds stay while it repeats them.
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "h"})).unwrap_err();
    assert_eq!(
        (e.code, &e.details["features"]),
        (Code::HasDependents, &json!(["pat"]))
    );
}

#[test]
fn the_model_is_its_solids() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        call(s, "feature.add", f).unwrap()
    };
    add(
        &mut s,
        json!({"type": "box", "id": "a", "params": {"x": 10, "y": 10, "z": 10}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "c", "operation": "cut",
               "params": {"x": 4, "y": 20, "z": 20}, "placement": {"origin": [8, -5, -5]}}),
    );
    let r = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let part = &r["parts"][0];
    let solid = &part["solids"][0];
    assert_eq!(part["solids"].as_array().unwrap().len(), 1);
    assert_eq!(solid["solid"], "a");
    assert_eq!(solid["features"], json!(["a", "c"]));
    assert_eq!((&solid["ok"], &solid["shown"]), (&json!(true), &json!("c")));
    assert_eq!(part["features"][1]["solids"], json!(["a"]));
    assert_eq!(part["features"][1]["operation"], "cut");
    assert!(part["features"][0].get("operation").is_none());
    assert_eq!(solid["hash"], part["features"][1]["hash"]);
    // Meshes are the solids', named by founder.
    let m = call(&mut s, "mesh.get", json!({"part": "p"})).unwrap();
    assert_eq!(m["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(m["bodies"][0]["feature"], "a");
    assert_eq!(m["bodies"][0]["hash"], solid["hash"]);
    let e = call(&mut s, "mesh.get", json!({"part": "p", "feature": "c"})).unwrap_err();
    assert_eq!(e.code, Code::ReferenceWrongKind);
    assert_eq!(e.details["solids"], json!(["a"]));
    // Inspect shows the model, or any feature's state.
    let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    let b = &v["bodies"][0];
    assert_eq!((&b["solid"], &b["feature"]), (&json!("a"), &json!("c")));
    let cut_face = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["origin"]["feature"] == "c")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let own = call(&mut s, "inspect", json!({"part": "p", "feature": "a"})).unwrap();
    assert_eq!(own["bodies"][0]["counts"]["faces"], 6);
    // A reference names the solid, and finds what the model shows.
    let one = call(
        &mut s,
        "inspect",
        json!({"part": "p", "entity": format!("p/a/{cut_face}")}),
    )
    .unwrap();
    assert_eq!((&one["solid"], &one["kind"]), (&json!("a"), &json!("face")));
    let mut live = Live::new();
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let picked = format!("p/a/{cut_face}");
    let r = call_live(
        &mut s,
        &mut live,
        Some(&human),
        "selection.set",
        json!({"entities": [picked]}),
    )
    .unwrap();
    assert_eq!(r["selection"], json!([picked]));
    // The cut's own ID names no solid.
    let e = call_live(
        &mut s,
        &mut live,
        Some(&human),
        "selection.set",
        json!({"entities": [format!("p/c/{cut_face}")]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound);
    assert_eq!(e.details["errors"][0]["details"]["solids"], json!(["a"]));
    // A tip that fails leaves the solid showing its last good state,
    // and failed.
    add(
        &mut s,
        json!({"type": "box", "id": "miss", "operation": "cut", "targets": ["a"],
               "params": {"x": 100, "y": 100, "z": 100},
               "placement": {"origin": [-50, -50, -50]}}),
    );
    let e = call(&mut s, "rebuild", json!({"part": "p"})).unwrap_err();
    let solid = &e.details["parts"][0]["solids"][0];
    assert_eq!(
        (&solid["ok"], &solid["shown"]),
        (&json!(false), &json!("c"))
    );
    assert_eq!(solid["error"]["code"], "body_emptied");
    let m = call(&mut s, "mesh.get", json!({"part": "p"})).unwrap();
    assert_eq!(m["bodies"][0]["hash"], solid["hash"]);
}

#[test]
fn rebuild_and_inspect() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "params": {"x": 1, "y": 2, "z": 3}, "id": "b"}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "s"}),
    )
    .unwrap();
    let r = call(&mut s, "rebuild", json!({})).unwrap();
    let part = &r["parts"][0];
    assert_eq!(part["failed"], 0);
    assert_eq!(part["features"][1]["type"], "sphere");
    assert_eq!(
        part["features"][0]["counts"],
        json!({"faces": 6, "edges": 12, "vertices": 8})
    );
    let all = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    assert_eq!(all["bodies"].as_array().unwrap().len(), 2);
    let one = call(&mut s, "inspect", json!({"part": "p", "feature": "s"})).unwrap();
    assert_eq!(one["bodies"][0]["feature"], "s");
    let name = all["bodies"][0]["edges"][3]["name"].as_str().unwrap();
    let e = call(&mut s, "inspect", json!({"part": "p", "entity": name})).unwrap();
    assert_eq!(
        (e["feature"].as_str(), e["kind"].as_str()),
        (Some("b"), Some("edge"))
    );
    let e = call(&mut s, "inspect", json!({"part": "p", "entity": "0"})).unwrap_err();
    assert_eq!(e.code, Code::NotFound);
    for (list, kind) in [("faces", "face"), ("edges", "edge"), ("vertices", "vertex")] {
        let name = all["bodies"][0][list][0]["name"].as_str().unwrap();
        let e = call(&mut s, "inspect", json!({"part": "p", "entity": name})).unwrap();
        assert_eq!(e["kind"], kind);
        // The full reference, as Copy reference and `selection` give it.
        let full = format!("p/b/{name}");
        let e = call(&mut s, "inspect", json!({"part": "p", "entity": full})).unwrap();
        assert_eq!(
            (e["kind"].as_str(), e["feature"].as_str()),
            (Some(kind), Some("b"))
        );
    }
    let elsewhere = format!("q/b/{name}");
    let e = call(&mut s, "inspect", json!({"part": "p", "entity": elsewhere})).unwrap_err();
    assert_eq!(e.code, Code::NotFound);
    let wrong_feature = format!("p/s/{name}");
    let e = call(
        &mut s,
        "inspect",
        json!({"part": "p", "entity": wrong_feature}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound);
}

#[test]
fn sketches_are_added_on_a_plane() {
    let (dir, mut s) = with_part();
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch"}),
    )
    .unwrap();
    assert_eq!(
        r["feature"],
        json!({"id": "sketch-1", "type": "sketch", "plane": "xy",
               "entities": {}, "constraints": {}})
    );
    let text = fs::read_to_string(dir.path().join("parts/p/features/sketch-1.json")).unwrap();
    assert!(text.contains("\"format\": 2"));
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "side", "plane": "zx"}),
    )
    .unwrap();
    assert_eq!(r["feature"]["plane"], "zx");
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "up",
               "placement": {"origin": [0, 0, "5 mm"]}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["placement"]["origin"][2]["m"], 0.005);
    assert!(r["feature"].get("plane").is_none());
    // Moved to another plane, and off it again.
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "side", "placement": {"origin": [0, "1 mm", 0]}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["placement"]["z"], json!([0, 1, 0]));
    assert_eq!(r["feature"]["placement"]["x"], json!([0, 0, 1]));
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "side", "plane": "yz"}),
    )
    .unwrap();
    assert_eq!(r["feature"]["plane"], "yz");
    let show = call(&mut s, "feature.show", json!({"part": "p", "id": "side"})).unwrap();
    assert_eq!(show["plane"], "yz");
    for (method, params, code) in [
        // Not an origin plane: a feature of the part, which it lacks.
        (
            "feature.add",
            json!({"type": "sketch", "plane": "xz"}),
            Code::NotFound,
        ),
        (
            "feature.add",
            json!({"type": "sketch", "plane": "origin"}),
            Code::InvalidParam,
        ),
        (
            "feature.add",
            json!({"type": "sketch", "params": {"x": 1}}),
            Code::InvalidParam,
        ),
        (
            "feature.add",
            json!({"type": "sketch", "plane": "xy",
                               "placement": {"z": [0, 0, 1]}}),
            Code::Usage,
        ),
        (
            "feature.add",
            json!({"type": "sphere", "params": {"radius": 1},
                               "plane": "xy"}),
            Code::InvalidParam,
        ),
        (
            "feature.edit",
            json!({"id": "side", "params": {"x": 1}}),
            Code::InvalidParam,
        ),
    ] {
        let mut params = params;
        params["part"] = json!("p");
        let e = call(&mut s, method, params.clone()).unwrap_err();
        assert_eq!(e.code, code, "{params}");
    }
}

#[test]
fn sketches_rebuild_to_their_state() {
    let (dir, mut s) = with_sketch();
    let r = call(&mut s, "rebuild", json!({})).unwrap();
    let f = &r["parts"][0]["features"][0];
    assert_eq!(
        (&f["type"], &f["ok"], &f["sketch"]),
        (
            &json!("sketch"),
            &json!(true),
            &json!({"state": "under", "dof": 4, "stale": false})
        )
    );
    // A sketch has no body: no hash, no mesh, nothing to inspect.
    assert!(f.get("hash").is_none());
    assert!(r.get("warnings").is_none());
    let m = call(&mut s, "mesh.get", json!({"part": "p"})).unwrap();
    assert_eq!(m["bodies"], json!([]));
    let i = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    assert_eq!(i["bodies"], json!([]));
    // A parameter edited behind ryucad's back makes the sketch stale.
    let params =
        |w: &str| json!({"format": 1, "kind": "ryucad.parameters", "parameters": {"width": w}});
    let path = dir.path().join("parts/p/parameters.json");
    write_json(&path, &params("15 mm")).unwrap();
    let r = call(&mut s, "rebuild", json!({})).unwrap();
    assert_eq!(r["parts"][0]["features"][0]["sketch"]["stale"], true);
    assert_eq!(r["warnings"][0]["code"], "sketch_stale");
    assert_eq!(r["warnings"][0]["feature"], "s");
    // One it can't solve fails alone.
    write_json(&path, &params("50 mm")).unwrap();
    let e = call(&mut s, "rebuild", json!({})).unwrap_err();
    let f = &e.details["parts"][0]["features"][0];
    assert_eq!(f["error"]["code"], "sketch_unsolved");
}

/// The rebuild report of feature `f` in part `p`.
fn built(s: &mut Session, f: &str) -> Value {
    let r = match call(s, "rebuild", json!({"part": "p"})) {
        Ok(r) => r,
        Err(e) => e.details,
    };
    r["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == f)
        .unwrap()
        .clone()
}

#[test]
fn sketches_extrude_and_revolve_into_bodies() {
    let (dir, mut s) = with_sketch();
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "sketch": "s",
               "extent": {"type": "blind", "length": "width / 4"}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["id"], "extrude-1");
    assert_eq!(
        r["feature"]["extent"]["length"],
        json!({"value": "width / 4", "m": 0.005, "expr": true})
    );
    let text = fs::read_to_string(dir.path().join("parts/p/features/extrude-1.json")).unwrap();
    assert!(
        !text.contains("reverse") && !text.contains("loops"),
        "{text}"
    );
    let b = built(&mut s, "extrude-1");
    assert_eq!(b["counts"], json!({"faces": 6, "edges": 12, "vertices": 8}));
    // About its left side, a full turn: a solid cylinder.
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "revolve", "id": "r", "sketch": "s",
               "axis": "l4", "angle": "full"}),
    )
    .unwrap();
    let b = built(&mut s, "r");
    assert_eq!(b["ok"], true, "{b}");
    assert_eq!(b["counts"]["faces"], 3);
    // A quarter turn, both ways, has two more faces: its ends.
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "r", "angle": 90, "symmetric": true}),
    )
    .unwrap();
    assert_eq!(r["feature"]["angle"]["value"], "90 deg");
    assert_eq!(built(&mut s, "r")["counts"]["faces"], 5);
    // Reversed and symmetric extrudes, and back.
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "extrude-1", "reverse": true}),
    )
    .unwrap();
    assert_eq!(built(&mut s, "extrude-1")["ok"], true);
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "extrude-1", "reverse": false}),
    )
    .unwrap();
    assert!(r["feature"].get("reverse").is_none());
    let show = call(&mut s, "feature.show", json!({"part": "p", "id": "r"})).unwrap();
    assert_eq!(
        (show["axis"].as_str(), show["symmetric"].as_bool()),
        (Some("l4"), Some(true))
    );
}

#[test]
fn sweeps_refuse_what_cant_build() {
    let (dir, mut s) = with_sketch();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "ball", "params": {"radius": 1}}),
    )
    .unwrap();
    let blind = json!({"type": "blind", "length": "5 mm"});
    for (params, code) in [
        (
            json!({"type": "extrude", "sketch": "ghost", "extent": blind}),
            Code::NotFound,
        ),
        (
            json!({"type": "extrude", "sketch": "ball", "extent": blind}),
            Code::ReferenceWrongKind,
        ),
        (
            json!({"type": "extrude", "sketch": "s", "extent": blind, "first": true}),
            Code::ReferenceForward,
        ),
        (
            json!({"type": "extrude", "sketch": "s", "extent": {"type": "blind", "length": 0}}),
            Code::InvalidExtent,
        ),
        (
            json!({"type": "extrude", "sketch": "s", "extent": blind, "axis": "l1"}),
            Code::InvalidParam,
        ),
        (
            json!({"type": "extrude", "sketch": "s"}),
            Code::InvalidDocument,
        ),
        (
            json!({"type": "revolve", "sketch": "s", "axis": "l4", "angle": "400 deg"}),
            Code::InvalidExtent,
        ),
    ] {
        let mut params = params;
        params["part"] = json!("p");
        let e = call(&mut s, "feature.add", params.clone()).unwrap_err();
        assert_eq!(e.code, code, "{params}: {e}");
    }
    for (params, code) in [
        (json!({"axis": "l9", "angle": 90}), Code::NotFound),
        (json!({"axis": "p1", "angle": 90}), Code::ReferenceWrongKind),
        (
            json!({"axis": "l4", "angle": 90, "loops": ["q"]}),
            Code::NotFound,
        ),
    ] {
        let mut params = params;
        params["part"] = json!("p");
        params["type"] = json!("revolve");
        params["sketch"] = json!("s");
        let e = call(&mut s, "feature.add", params.clone()).unwrap_err();
        assert_eq!(e.code, code, "{params}: {e}");
    }
    // What only the rebuild can tell, each in the sketch's terms: the
    // diagonal crosses the rectangle, and isn't on a loop.
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "revolve", "id": "r", "sketch": "s", "axis": "l5",
                "angle": 90}),
    )
    .unwrap();
    let b = built(&mut s, "r");
    assert_eq!(b["error"]["code"], "profile_invalid");
    assert_eq!(b["error"]["details"]["entities"][1], "l5");
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "r", "loops": ["l5"]}),
    )
    .unwrap();
    let b = built(&mut s, "r");
    assert_eq!(b["error"]["code"], "profile_invalid");
    assert_eq!(b["error"]["details"]["entities"], json!(["l5"]));
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "r", "axis": "l4", "loops": ["l2"]}),
    )
    .unwrap();
    assert_eq!(built(&mut s, "r")["ok"], true);
    // A sketch that fails takes its sweeps with it.
    let params =
        |w: &str| json!({"format": 1, "kind": "ryucad.parameters", "parameters": {"width": w}});
    write_json(
        &dir.path().join("parts/p/parameters.json"),
        &params("50 mm"),
    )
    .unwrap();
    let b = built(&mut s, "r");
    assert_eq!(b["error"]["code"], "dependency_failed");
    assert_eq!(b["error"]["details"]["dependency"], "s");
    assert_eq!(b["error"]["details"]["cause"], "sketch_unsolved");
}

#[test]
fn inspect_says_where_sweeps_came_from() {
    let (_dir, mut s) = with_sketch();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                "extent": {"length": "5 mm"}}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "revolve", "id": "r", "sketch": "s", "axis": "l4",
                "angle": 90}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "revolve", "id": "full", "sketch": "s", "axis": "l4",
                "angle": "full"}),
    )
    .unwrap();
    for f in ["e", "r", "full"] {
        let v = call(&mut s, "inspect", json!({"part": "p", "feature": f})).unwrap();
        let b = &v["bodies"][0];
        for list in ["faces", "edges", "vertices"] {
            for e in b[list].as_array().unwrap() {
                assert_eq!(e["origin"]["sketch"], "s", "{f} {list}: {e}");
                assert_eq!(e["origin"]["feature"], f, "{f} {list}: {e}");
            }
        }
    }
    let v = call(&mut s, "inspect", json!({"part": "p", "feature": "e"})).unwrap();
    let b = &v["bodies"][0];
    let origins: Vec<&Value> = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["origin"])
        .collect();
    assert!(origins.contains(&&json!({"feature": "e", "sketch": "s", "entity": "l1"})));
    assert!(
        origins.contains(&&json!({"feature": "e", "sketch": "s", "cap": "start", "loop": "p1"}))
    );
    assert!(origins.contains(&&json!({"feature": "e", "sketch": "s", "cap": "end", "loop": "p1"})));
    let near = |a: &Value, want: [f64; 3]| {
        for k in 0..3 {
            assert!(
                (a[k].as_f64().unwrap() - want[k]).abs() < 1e-9,
                "{a} != {want:?}"
            );
        }
    };
    near(&b["bounds"]["min"], [0.0, 0.0, 0.0]);
    near(&b["bounds"]["max"], [0.02, 0.01, 0.005]);
    // An origin is found by name too.
    let side = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["origin"] == json!({"feature": "e", "sketch": "s", "entity": "l2"}))
        .unwrap();
    let one = call(
        &mut s,
        "inspect",
        json!({"part": "p", "entity": format!("p/e/{}", side["name"].as_str().unwrap())}),
    )
    .unwrap();
    assert_eq!(one["entity"]["origin"]["entity"], "l2");
    // Display meshes are sized to the body, not a metre.
    let m = call(
        &mut s,
        "mesh.get",
        json!({"part": "p", "feature": "e", "quality": "coarse"}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 20, "y": 10, "z": 5}}),
    )
    .unwrap();
    let b = call(
        &mut s,
        "mesh.get",
        json!({"part": "p", "feature": "b", "quality": "coarse"}),
    )
    .unwrap();
    // The same box as a primitive: the same chord.
    let chord = m["bodies"][0]["params"]["chord"].as_f64().unwrap();
    let want = b["bodies"][0]["params"]["chord"].as_f64().unwrap();
    assert!((chord - want).abs() < 1e-9 * want, "{chord} vs {want}");
}

#[test]
fn sweeps_keep_their_sketch_before_them() {
    let (_dir, mut s) = with_sketch();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "ball", "params": {"radius": 1}}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "revolve", "id": "r", "sketch": "s", "axis": "l4",
                "angle": 90, "loops": ["l1"]}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "extrude", "id": "e", "sketch": "s",
                "extent": {"type": "symmetric", "length": "4 mm"}}),
    )
    .unwrap();
    let e = call(&mut s, "feature.delete", json!({"part": "p", "id": "s"})).unwrap_err();
    assert_eq!(
        (e.code, &e.details["features"]),
        (Code::HasDependents, &json!(["r", "e"]))
    );
    let e = call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "s", "after": "e"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceForward);
    let e = call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "r", "first": true}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::ReferenceForward);
    // Moving what nothing sweeps, or a sweep that stays behind its sketch, is fine.
    call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "ball", "first": true}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.move",
        json!({"part": "p", "id": "r", "after": "e"}),
    )
    .unwrap();
    // What a sweep names stays in its sketch.
    for gone in ["l4", "l1"] {
        let e = call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": [{"op": "remove", "id": gone}]}),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, &e.details["entity"]),
            (Code::HasDependents, &json!(gone))
        );
    }
    // An extent's length alone keeps its type.
    let r = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "e", "extent": {"length": "8 mm"}}),
    )
    .unwrap();
    assert_eq!(r["feature"]["extent"]["type"], "symmetric");
    assert_eq!(r["feature"]["extent"]["length"]["m"], 0.008);
}

#[test]
fn a_failing_feature_fails_the_rebuild_but_reports_everything() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "ok"}),
    )
    .unwrap();
    call(&mut s, "feature.add", json!({"part": "p", "type": "torus", "params": {"major_radius": 1, "minor_radius": 1}, "id": "bad"})).unwrap();
    let e = call(&mut s, "rebuild", json!({"part": "p"})).unwrap_err();
    assert_eq!(e.code, Code::RebuildFailed);
    let features = &e.details["parts"][0]["features"];
    assert_eq!(features[0]["ok"], true);
    assert_eq!(features[1]["error"]["code"], "rebuild_failed");
    // Inspect still shows what did build.
    let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    assert_eq!(v["bodies"].as_array().unwrap().len(), 1);
}

/// A rebuild's report is written as text (#533): the bytes a `Value`
/// of it gives, passing and failing, an assembly's occurrences in
/// their sorted place.
#[test]
fn a_rebuilds_text_is_its_values() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "params": {"x": 1, "y": 2, "z": 3}, "id": "b"}),
    )
    .unwrap();
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    for id in ["i1", "i2"] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "frame", "type": "instance", "of": "p", "id": id}),
        )
        .unwrap();
    }
    let raw = |s: &mut Session, params: Value| {
        let req = Request::from_rpc("rebuild", Some(params)).unwrap();
        answer_live(s, None, None, req).unwrap().raw.expect("text")
    };
    let Raw::Result(text) = raw(&mut s, json!({})) else {
        panic!("the project rebuilds")
    };
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(text, v.to_string());
    assert_eq!(
        v["parts"][0]["occurrences"].as_array().unwrap().len(),
        2,
        "{v}"
    );
    assert_eq!(v, call(&mut s, "rebuild", json!({})).unwrap());
    call(&mut s, "feature.add", json!({"part": "p", "type": "torus", "params": {"major_radius": 1, "minor_radius": 1}, "id": "bad"})).unwrap();
    for params in [json!({}), json!({"part": "p"})] {
        let Raw::Error { code, details, .. } = raw(&mut s, params.clone()) else {
            panic!("a feature fails")
        };
        assert_eq!(code, Code::RebuildFailed);
        let v: Value = serde_json::from_str(&details).unwrap();
        assert_eq!(details, v.to_string());
        assert_eq!(v, call(&mut s, "rebuild", params).unwrap_err().details);
    }
}

#[test]
fn check_format_reports_every_kind_of_problem() {
    let (dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "params": {"radius": 1}, "id": "a"}),
    )
    .unwrap();
    assert_eq!(
        call(&mut s, "check_format", json!({})).unwrap()["clean"],
        true
    );
    let root = dir.path();
    let a = root.join("parts/p/features/a.json");
    let compact = serde_json::to_string(
        &crate::doc::canonical::parse(&fs::read_to_string(&a).unwrap()).unwrap(),
    )
    .unwrap();
    fs::write(&a, compact).unwrap();
    fs::write(
        root.join("parts/p/features/orphan.json"),
        fs::read_to_string(&a).unwrap(),
    )
    .unwrap();
    fs::write(root.join("parts/p/features/broken.json"), "{").unwrap();
    fs::write(root.join("parts/p/stray.txt"), "").unwrap();
    // ryupdm's files are known, and must be canonical too.
    fs::write(root.join("parts/p/properties.json"), "{\"name\":\"x\"}").unwrap();
    fs::write(root.join("ryupdm.json"), "{\"format\":1}").unwrap();
    let r = call(&mut s, "check_format", json!({})).unwrap();
    assert_eq!(r["clean"], false);
    for f in [
        "parts/p/features/a.json",
        "parts/p/properties.json",
        "ryupdm.json",
    ] {
        assert!(
            r["non_canonical"].as_array().unwrap().contains(&json!(f)),
            "{f}: {r}"
        );
    }
    assert_eq!(
        r["orphans"],
        json!([
            "parts/p/features/broken.json",
            "parts/p/features/orphan.json"
        ])
    );
    assert_eq!(r["errors"][0]["code"], "invalid_json");
    assert_eq!(r["unknown"], json!(["parts/p/stray.txt"]));
}

#[test]
fn a_panic_is_an_internal_error_and_drops_the_session() {
    let (dir, _) = fresh();
    let mut slot = None;
    let r = handle_safely(&mut slot, None, None, dir.path(), Request::PartList {})
        .unwrap()
        .result;
    assert_eq!(r["parts"], json!([]));
    assert!(slot.is_some());
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let stopped = guarded::<Value>(&mut slot, dir.path(), false, |_| panic!("boom"));
    let e = stopped
        .expect_err("it stops")
        .answer(None::<&mut Live>, None, None);
    std::panic::set_hook(prev);
    assert_eq!(
        (e.code, e.details["panic"].as_str()),
        (Code::Internal, Some("boom"))
    );
    assert!(slot.is_none());
    assert!(handle_safely(&mut slot, None, None, dir.path(), Request::PartList {}).is_ok());
}

/// A `batch` creating the parts `a` and `b`, which panics with `a`'s file
/// written and `b`'s not, and its error (#2662). Somebody else saves
/// `theirs`, each a file and its bytes, before the panic.
fn stopped_batch(
    root: &Path,
    slot: &mut Option<Session>,
    live: Option<&mut Live>,
    theirs: &[(&str, &str)],
) -> Error {
    let ops = json!({"ops": [
        {"method": "part.create", "params": {"part": "a"}},
        {"method": "part.create", "params": {"part": "b"}},
    ]});
    let part = |p: &str| root.join("parts").join(p).join("part.json");
    let saves = theirs
        .iter()
        .map(|(p, text)| (part(p), text.as_bytes().to_vec()));
    ryu_doc::testing::panic_after_writing_and(&part("a"), saves.collect());
    let req = Request::from_rpc("batch", Some(ops)).unwrap();
    let e = handle_safely(slot, live, None, root, req).err();
    let e = e.expect("it stops partway");
    assert_eq!(e.code, Code::Internal);
    assert_eq!(e.details["written"], json!(["parts/a/part.json"]));
    assert_eq!(e.details["unwritten"], json!(["parts/b/part.json"]));
    for named in ["parts/a/part.json", "but not parts/b/part.json"] {
        assert!(e.message.contains(named), "{}", e.message);
    }
    e
}

#[test]
fn a_write_stopped_partway_is_named_and_undone() {
    let (dir, _) = fresh();
    let root = dir.path().canonicalize().unwrap();
    let (mut slot, mut live) = (None, Live::new());
    let ask = |live: &mut Live, slot: &mut Option<Session>, method: &str| {
        let req = Request::from_rpc(method, Some(json!({}))).unwrap();
        handle_safely(slot, Some(live), None, &root, req).map(|a| a.result)
    };
    ask(&mut live, &mut slot, "part.list").unwrap();
    let e = stopped_batch(&root, &mut slot, Some(&mut live), &[]);
    assert!(e.message.contains("`ryucad undo`"), "{}", e.message);
    assert_eq!(live.log.entries().last().unwrap().method, "batch");
    let parts = ask(&mut live, &mut slot, "part.list").unwrap();
    assert_eq!(parts["parts"].as_array().unwrap().len(), 1);
    ask(&mut live, &mut slot, "undo").unwrap();
    assert!(!root.join("parts/a/part.json").exists());
    let parts = ask(&mut live, &mut slot, "part.list").unwrap();
    assert_eq!(parts["parts"], json!([]));
}

/// Somebody else's save between the request's write and the panic is
/// theirs: the entry holds what the request wrote, and `undo` refuses.
#[test]
fn undoing_a_stopped_write_keeps_a_save_made_since() {
    let (dir, _) = fresh();
    let root = dir.path().canonicalize().unwrap();
    let (mut slot, mut live) = (None, Live::new());
    let mut undo = |live: &mut Live| {
        let req = Request::from_rpc("undo", Some(json!({}))).unwrap();
        handle_safely(&mut slot, Some(live), None, &root, req).map(|a| a.result)
    };
    let theirs = r#"{"format": 1, "kind": "ryucad.part", "name": "theirs"}"#;
    stopped_batch(&root, &mut None, Some(&mut live), &[("a", theirs)]);
    let entry = live.log.entries().last().unwrap();
    assert_eq!(entry.files[0].before, None);
    let made = entry.files[0].after.as_deref().expect("it wrote the file");
    assert!(!made.is_empty() && made != theirs.as_bytes());
    let e = undo(&mut live).expect_err("their save stands");
    assert_eq!(e.code, Code::UndoConflict);
    assert_eq!(e.details["files"], json!(["parts/a/part.json"]));
    let kept = std::fs::read_to_string(root.join("parts/a/part.json")).unwrap();
    assert_eq!(kept, theirs);
}

/// A file the request never reached is nobody's but its saver's.
#[test]
fn a_file_a_stopped_write_never_reached_isnt_in_its_entry() {
    let (dir, _) = fresh();
    let root = dir.path().canonicalize().unwrap();
    let (mut slot, mut live) = (None, Live::new());
    let theirs = r#"{"format": 1, "kind": "ryucad.part", "name": "theirs"}"#;
    stopped_batch(&root, &mut None, Some(&mut live), &[("b", theirs)]);
    let entry = live.log.entries().last().unwrap();
    let paths: Vec<&str> = entry.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["parts/a/part.json"]);
    let req = Request::from_rpc("undo", Some(json!({}))).unwrap();
    handle_safely(&mut slot, Some(&mut live), None, &root, req).unwrap();
    assert!(!root.join("parts/a/part.json").exists());
    let kept = std::fs::read_to_string(root.join("parts/b/part.json")).unwrap();
    assert_eq!(kept, theirs);
}

/// A file a stopped request had deleted comes back with `undo`, the same
/// bytes.
#[test]
fn undoing_a_stopped_write_brings_back_a_deleted_file() {
    let (dir, _) = fresh();
    let root = dir.path().canonicalize().unwrap();
    let (mut slot, mut live) = (None, Live::new());
    let mut ask = |live: &mut Live, method: &str, params: Value| {
        let req = Request::from_rpc(method, Some(params)).unwrap();
        handle_safely(&mut slot, Some(live), None, &root, req).map(|a| a.result)
    };
    ask(&mut live, "part.create", json!({"part": "p"})).unwrap();
    let cube = json!({"part": "p", "id": "b", "type": "box", "params": {"x": 1, "y": 1, "z": 1}});
    ask(&mut live, "feature.add", cube).unwrap();
    // As somebody wrote it by hand: not the bytes ryucad would write.
    let rel = "parts/p/features/b.json";
    let at = rel.split('/').fold(root.clone(), |p, s| p.join(s));
    let by_hand = std::fs::read_to_string(&at).unwrap() + "\n\n";
    std::fs::write(&at, &by_hand).unwrap();
    ryu_doc::testing::panic_after_writing(&at);
    let ops = json!({"ops": [
        {"method": "feature.delete", "params": {"part": "p", "id": "b"}},
        {"method": "part.create", "params": {"part": "q"}},
    ]});
    let e = ask(&mut live, "batch", ops).expect_err("it stops partway");
    assert_eq!(e.code, Code::Internal);
    assert!(
        e.details["written"]
            .as_array()
            .unwrap()
            .contains(&json!(rel))
    );
    assert!(!at.exists());
    ask(&mut live, "undo", json!({})).unwrap();
    assert_eq!(std::fs::read_to_string(&at).unwrap(), by_hand);
}

#[test]
fn a_write_stopped_partway_with_no_daemon_says_what_git_can_do() {
    let (dir, _) = fresh();
    let root = dir.path().canonicalize().unwrap();
    let e = stopped_batch(&root, &mut None, None, &[]);
    assert!(e.message.contains("`git restore <file>`"), "{}", e.message);
    assert!(!e.message.contains("undo`"), "{}", e.message);
}

#[test]
fn daemon_requests_need_a_daemon() {
    let (_dir, mut s) = fresh();
    let e = call(&mut s, "daemon.status", json!({})).unwrap_err();
    assert_eq!(e.code, Code::Usage);
}
#[test]
fn annotations_are_announced_with_their_derived_states() {
    let (_dir, mut s, face) = crate::annotation::tests::plate();
    let mut live = Live::new();
    let sub = live.hub.subscribe("p-x", &[Topic::Annotations]);
    // The first reading is what the subscription starts from.
    crate::server::publish(&mut live, &mut s);
    let id = call_live(
        &mut s,
        &mut live,
        None,
        "annotation.create",
        json!({"pins": [{"ref": face}], "comment": "here"}),
    )
    .unwrap()["annotation"]["id"]
        .clone();
    crate::server::flush(&mut live, &mut s);
    let notes = drained(&sub);
    let n = notes
        .iter()
        .find(|v| v["method"] == "annotation.changed")
        .expect("told");
    assert_eq!(n["params"]["annotations"][0]["id"], id);
    assert_eq!(n["params"]["annotations"][0]["outdated"], false);
    // The model moving the pin away is news too.
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.delete",
        json!({"part": "plate", "id": "slab"}),
    )
    .unwrap();
    crate::server::flush(&mut live, &mut s);
    let notes = drained(&sub);
    let n = notes
        .iter()
        .find(|v| v["method"] == "annotation.changed")
        .expect("told");
    assert_eq!(n["params"]["annotations"][0]["outdated"], true);
    call_live(
        &mut s,
        &mut live,
        None,
        "annotation.delete",
        json!({"id": id}),
    )
    .unwrap();
    crate::server::flush(&mut live, &mut s);
    let notes = drained(&sub);
    let n = notes
        .iter()
        .find(|v| v["method"] == "annotation.changed")
        .expect("told");
    assert_eq!(n["params"]["removed"], json!([id]));
}

#[test]
fn a_participant_sets_its_own_mode() {
    let (_dir, mut s) = fresh();
    let mut live = Live::new();
    let h = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    assert_eq!(live.get(&h).unwrap().view.mode, live::Mode::View);
    let v = call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "annotate"}),
    )
    .unwrap();
    assert_eq!(
        v,
        json!({"participant": h, "mode": "annotate", "seq": live.seq(&h)})
    );
    assert_eq!(live.get(&h).unwrap().to_json()["mode"], "annotate");
    // No request sets another's: an agent sets only its own.
    call_live(
        &mut s,
        &mut live,
        None,
        "participant.mode",
        json!({"mode": "edit"}),
    )
    .unwrap();
    assert_eq!(live.get(&h).unwrap().view.mode, live::Mode::Annotate);
    let e = call(&mut s, "participant.mode", json!({"mode": "edit"})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
    let e = call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "write"}),
    )
    .unwrap_err();
    // An unknown mode is refused as any unknown variant is.
    assert_eq!(e.code, Code::Usage);
}

#[test]
fn a_humans_writes_are_refused_outside_their_mode_and_an_agents_never() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let mut live = Live::new();
    let h = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let add = json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1}});
    let note = json!({"pins": [], "comment": "here"});
    let e = call_live(&mut s, &mut live, Some(&h), "feature.add", add.clone()).unwrap_err();
    assert_eq!(e.code, Code::ParticipantMode);
    assert_eq!(e.details["mode"], "view");
    assert_eq!(e.details["needs"], json!(["edit"]));
    let e = call_live(
        &mut s,
        &mut live,
        Some(&h),
        "annotation.create",
        note.clone(),
    )
    .unwrap_err();
    assert_eq!(e.details["needs"], json!(["annotate", "edit"]));
    // A mark is an annotation write like any other.
    let marked = json!({"pins": [], "comment": "here",
                        "camera": {"eye": [1, -1, 1], "target": [0, 0, 0], "up": [0, 0, 1],
                                   "projection": {"perspective": {"fov_deg": 40}}},
                        "marks": {"part": "p", "list": [{"kind": "line", "in": "view",
                                                         "xy_m": [[0, 0], [0.01, 0]]}]}});
    let e = call_live(&mut s, &mut live, Some(&h), "annotation.create", marked).unwrap_err();
    assert_eq!(e.code, Code::ParticipantMode);
    // Reading is never refused.
    call_live(&mut s, &mut live, Some(&h), "part.list", json!({})).unwrap();
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "annotate"}),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "annotation.create",
        note.clone(),
    )
    .unwrap();
    assert_eq!(
        call_live(&mut s, &mut live, Some(&h), "feature.add", add.clone())
            .unwrap_err()
            .code,
        Code::ParticipantMode
    );
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "edit"}),
    )
    .unwrap();
    call_live(&mut s, &mut live, Some(&h), "feature.add", add.clone()).unwrap();
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "annotation.create",
        note.clone(),
    )
    .unwrap();
    // An agent writes in any mode, and with no hello.
    let a = live.hello(live::Kind::Agent, Some("bot"), None).unwrap();
    call_live(
        &mut s,
        &mut live,
        Some(&a),
        "participant.mode",
        json!({"mode": "view"}),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        Some(&a),
        "feature.edit",
        json!({"part": "p", "id": "b", "params": {"x": 2}}),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.edit",
        json!({"part": "p", "id": "b", "params": {"x": 3}}),
    )
    .unwrap();
    // Undo is a write.
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "annotate"}),
    )
    .unwrap();
    assert_eq!(
        call_live(&mut s, &mut live, Some(&h), "undo", json!({}))
            .unwrap_err()
            .code,
        Code::ParticipantMode
    );
}

#[test]
fn a_view_mode_humans_dependency_fetch_is_refused_before_it_fetches() {
    use ryu_session::Serve;
    let (_dir, s) = fresh();
    let mut slot = Some(s);
    let mut live = Live::new();
    let h = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let a = live.hello(live::Kind::Agent, Some("bot"), None).unwrap();
    let add =
        Request::from_rpc("deps.add", Some(json!({"url": "file:///nowhere/lib.git"}))).unwrap();
    let job = Job::default();
    // An agent's fetch is prepared without the lock; the human's isn't
    // prepared at all, since `handle` refuses it.
    assert!(crate::Cad::prepare(&mut slot, &live, Some(&a), &add, &job).is_some());
    assert!(crate::Cad::prepare(&mut slot, &live, Some(&h), &add, &job).is_none());
    let update = Request::from_rpc("deps.update", Some(json!({}))).unwrap();
    assert!(crate::Cad::prepare(&mut slot, &live, Some(&h), &update, &job).is_none());
    call_live(
        slot.as_mut().unwrap(),
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "edit"}),
    )
    .unwrap();
    assert!(crate::Cad::prepare(&mut slot, &live, Some(&h), &add, &job).is_some());
}

#[test]
fn an_export_never_writes_over_a_project_file_whoever_asks() {
    // A human in View mode may export (the window does), so `out` may
    // never be one of the project's files: export is never logged.
    let (dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1}}),
    )
    .unwrap();
    for d in [
        "releases/p",
        "imports",
        "annotations",
        "measures",
        ".git",
        "out",
        "Parts/p",
        "Imports",
    ] {
        std::fs::create_dir_all(dir.path().join(d)).unwrap();
    }
    // Windows can't make a folder whose name ends in a space or a dot,
    // so `parts. /p` is made and judged only elsewhere.
    if cfg!(not(windows)) {
        std::fs::create_dir_all(dir.path().join("parts. /p")).unwrap();
    }
    let mut live = Live::new();
    let h = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let a = live.hello(live::Kind::Agent, Some("bot"), None).unwrap();
    let export =
        |out: &std::path::Path| json!({"part": "p", "format": "stl", "out": out.to_str().unwrap()});
    for rel in [
        "ryucad.json",
        ".gitattributes",
        "parts/p/part.json",
        "parts/p/features/b.json",
        "parts/p/new.json",
        "releases/p/A.json",
        "imports/x.step",
        "annotations/x.json",
        "measures/x.json",
        ".git/config",
        // Windows and macOS fold case, and Windows drops trailing dots
        // and spaces: refused on every platform.
        "RYUCAD.JSON",
        "Parts/p/part.json",
        "Imports/x.step",
        "ryucad.json.",
        "ryucad.json ",
        "parts. /p/part.json",
        // An NTFS stream names the file it's on (#581).
        "ryucad.json::$DATA",
    ]
    .into_iter()
    .filter(|rel| cfg!(not(windows)) || !rel.starts_with("parts. "))
    {
        let out = dir.path().join(rel);
        let before = std::fs::read(&out).ok();
        for who in [Some(h.as_str()), Some(a.as_str()), None] {
            let e = call_live(&mut s, &mut live, who, "export", export(&out)).expect_err(rel);
            assert_eq!(e.code, Code::InvalidParam, "{rel}: {e:?}");
            assert_eq!(e.details["param"], "out", "{rel}");
        }
        assert_eq!(std::fs::read(&out).ok(), before, "{rel} unchanged");
    }
    // Elsewhere in the project folder, or outside it, View may export.
    let beside = tempfile::tempdir().unwrap();
    for out in [
        dir.path().join("p.stl"),
        dir.path().join("out/p.stl"),
        beside.path().join("p.stl"),
    ] {
        call_live(&mut s, &mut live, Some(&h), "export", export(&out)).unwrap();
        assert!(out.exists(), "{}", out.display());
    }
}

#[test]
fn an_export_never_writes_over_a_project_file_through_an_alias_the_file_system_resolves() {
    // #581: APFS folds Unicode case (`ſ` is `s`) and NTFS answers to
    // 8.3 short names, past the spelled check's ASCII folding. An
    // `out` the file system resolves to a project file is refused;
    // one it doesn't is a new file, and the project's is untouched.
    let (dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1}}),
    )
    .unwrap();
    let project = dir.path().join("ryucad.json");
    let before = std::fs::read(&project).unwrap();
    #[allow(unused_mut)]
    let mut aliases = vec!["ryucad.j\u{17f}on".to_owned()];
    #[cfg(windows)]
    {
        let short = short_name(&project);
        // CI's Windows runners make 8.3 names on their temp volume;
        // a volume without them can't alias this way.
        assert!(
            short != "ryucad.json" || std::env::var_os("CI").is_none(),
            "no 8.3 name for {}: the case #581 needs isn't tested",
            project.display()
        );
        aliases.push(short);
    }
    for alias in aliases {
        let out = dir.path().join(&alias);
        let resolves = out.exists();
        let r = call(
            &mut s,
            "export",
            json!({"part": "p", "format": "stl", "out": out.to_str().unwrap()}),
        );
        if resolves {
            let e = r.expect_err(&alias);
            assert_eq!(e.code, Code::InvalidParam, "{alias}: {e:?}");
            assert_eq!(e.details["param"], "out", "{alias}");
        } else {
            r.unwrap();
        }
        assert_eq!(
            std::fs::read(&project).unwrap(),
            before,
            "{alias}: ryucad.json unchanged"
        );
    }
}

/// The 8.3 short name Windows gives `path`'s file, or its own name
/// where the volume makes none.
#[cfg(windows)]
fn short_name(path: &std::path::Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let long: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: `long` is NUL-terminated, and `buf.len()` is the room
    // `buf` gives the answer.
    let n = unsafe { GetShortPathNameW(long.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    assert!(
        n > 0 && (n as usize) < buf.len(),
        "GetShortPathNameW: {}",
        std::io::Error::last_os_error()
    );
    let short = std::path::PathBuf::from(String::from_utf16(&buf[..n as usize]).unwrap());
    short.file_name().unwrap().to_string_lossy().into_owned()
}

/// Every queued notification of `sub`, as JSON.
fn drained(sub: &crate::notify::Subscriber) -> Vec<Value> {
    sub.drain()
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn without_a_daemon_nobody_is_attached() {
    let (_dir, mut s) = fresh();
    let e = call(&mut s, "session.hello", json!({"kind": "agent"})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
    let r = call(&mut s, "participant.list", json!({})).unwrap();
    assert_eq!(r, json!({"participants": []}));
    let e = call(&mut s, "app.open", json!({})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
}

/// #755: a daemon's requests check only the paths file events name;
/// none checks every file (107,500 at design 192's benchmark).
#[test]
fn a_watched_daemon_s_requests_check_only_what_events_name() {
    let (_dir, s) = fresh();
    let marks = tempfile::tempdir().unwrap();
    let mut s = s.with_watch(&marks.path().join("m"));
    let mut live = Live::new();
    call_live(&mut s, &mut live, None, "part.create", json!({"part": "p"})).unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 1, "z": 1}}),
    )
    .unwrap();
    let full = |s: &Session| s.watch_status().unwrap()["full_checks"].as_u64().unwrap();
    let before = full(&s);
    for _ in 0..20 {
        call_live(
            &mut s,
            &mut live,
            None,
            "feature.list",
            json!({"part": "p"}),
        )
        .unwrap();
        call_live(&mut s, &mut live, None, "part.list", json!({})).unwrap();
    }
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.edit",
        json!({"part": "p", "id": "b", "params": {"x": 2}}),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.list",
        json!({"part": "p"}),
    )
    .unwrap();
    let w = s.watch_status().unwrap();
    assert_eq!(w["watching"], true, "{w}");
    assert_eq!(full(&s), before, "a request checked every file: {w}");
    // Where events can come late (macOS), a write's check checks every
    // file with no barrier and is counted apart (ryucad 52.G, #1750).
    let n = |k: &str| w[k].as_u64().unwrap();
    assert!(n("narrowed_checks") + n("write_checks") >= 42, "{w}");
    if ryu_session::fresh::EVENTS_IN_ORDER {
        assert_eq!(n("write_checks"), 0, "{w}");
    }
}

#[test]
fn hello_registers_a_participant() {
    let (_dir, mut s) = fresh();
    let mut live = Live::new();
    let r = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human", "name": "Dana"}),
    )
    .unwrap();
    let id = r["participant"].as_str().unwrap().to_owned();
    assert_eq!(
        r["session"]["participants"],
        json!([{"id": id, "kind": "human", "name": "Dana", "status": null, "selection": [],
                "camera": null, "highlights": [], "compare": null, "focus": null, "focus_by": null, "hidden": [],
                "xray": false, "see_through": [],
                "sections": [], "explode": null, "motion": null, "mode": "view",
                "following": null, "orbit_about": null, "measure": null, "seq": 0}])
    );
    // Announced once it had answered: the same, one announcement on.
    let mut list = call_live(&mut s, &mut live, Some(&id), "participant.list", json!({})).unwrap();
    assert_eq!(list["participants"][0]["seq"], 1);
    list["participants"][0]["seq"] = json!(0);
    assert_eq!(list, r["session"]);
}

/// #2666: a window's answer says which announcement of its participant it
/// is as of, so that it knows an older one that comes late. An agent's
/// answers are as they were.
#[test]
fn a_windows_answer_is_numbered_as_its_notification_is() {
    let (_dir, mut s) = fresh();
    let mut live = Live::new();
    let me = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let sub = live.hub.subscribe(&me, &[Topic::Participants]);
    let xray = |s: &mut Session, live: &mut Live, who: Option<&str>, on: bool| {
        call_live(s, live, who, "xray.set", json!({"on": on})).unwrap()
    };
    let told = || {
        let all = drained(&sub);
        assert_eq!(all.len(), 1, "{all:?}");
        all[0]["params"]["participant"].clone()
    };
    let a = xray(&mut s, &mut live, Some(&me), true);
    let first = told();
    assert_eq!(first["xray"], true);
    assert_eq!(a["seq"], first["seq"]);
    // The number is all that is new: a client that ignores it is told
    // what it always was.
    let mut old = first.clone();
    old.as_object_mut().unwrap().remove("seq");
    assert_eq!(old, live.get(&me).unwrap().to_json());
    assert!(a["seq"].as_u64().unwrap() > 0);
    // One that changes nothing is as of the same.
    let a = xray(&mut s, &mut live, Some(&me), true);
    assert!(drained(&sub).is_empty());
    assert_eq!(a["seq"], first["seq"]);
    // An agent's change is a later one, its answer unnumbered.
    let a = xray(&mut s, &mut live, None, false);
    assert_eq!(a["participant"], json!(me));
    assert_eq!(a.get("seq"), None);
    let agents = a;
    let of_me = (drained(&sub).into_iter())
        .map(|n| n["params"]["participant"].clone())
        .find(|p| p["id"] == json!(me))
        .unwrap();
    assert!(of_me["seq"].as_u64() > first["seq"].as_u64());
    // The window's answer is the agent's with the number added.
    let mut a = xray(&mut s, &mut live, Some(&me), false);
    assert_eq!(a["seq"], of_me["seq"]);
    a.as_object_mut().unwrap().remove("seq");
    assert_eq!(a, agents);
}

#[test]
fn sketch_entities_are_selected_highlighted_and_framed() {
    let (_dir, mut s) = with_sketch();
    let mut live = Live::new();
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let me = Some(human.as_str());
    let r = call_live(
        &mut s,
        &mut live,
        me,
        "selection.set",
        json!({"entities": ["p/s/l1", "p/s/p3"]}),
    )
    .unwrap();
    assert_eq!(r["selection"], json!(["p/s/l1", "p/s/p3"]));
    call_live(
        &mut s,
        &mut live,
        me,
        "highlight.set",
        json!({"entities": ["p/s/l2"], "style": "pending"}),
    )
    .unwrap();
    let e = call_live(
        &mut s,
        &mut live,
        me,
        "selection.set",
        json!({"entities": ["p/s/l9"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound);
    // Framing a line takes its two ends.
    let r = call_live(
        &mut s,
        &mut live,
        me,
        "camera.set",
        json!({"fit": ["p/s/l1"]}),
    )
    .unwrap();
    assert!(r["camera"]["target"][0].as_f64().unwrap() > 0.0);
    // An entity that goes drops out of the selection.
    call_live(
        &mut s,
        &mut live,
        None,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [{"op": "remove", "id": "l3"},
                                                        {"op": "remove", "id": "p3"},
                                                        {"op": "remove", "id": "l2"},
                                                        {"op": "remove", "id": "l5"}]}),
    )
    .unwrap();
    let r = call_live(&mut s, &mut live, None, "selection.get", json!({})).unwrap();
    assert_eq!(r["selection"], json!(["p/s/l1"]));
}

#[test]
fn selections_follow_the_model() {
    let (_dir, mut s) = with_part();
    let mut live = Live::new();
    for id in ["a", "b"] {
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": id, "params": {"x": 1, "y": 1, "z": 1}}),
        )
        .unwrap();
    }
    let face = |s: &mut Session, f: &str| {
        let v = call(s, "inspect", json!({"part": "p", "feature": f})).unwrap();
        format!(
            "p/{f}/{}",
            v["bodies"][0]["faces"][0]["name"].as_str().unwrap()
        )
    };
    let (fa, fb) = (face(&mut s, "a"), face(&mut s, "b"));
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = call_live(
        &mut s,
        &mut live,
        Some(&human),
        "selection.set",
        json!({"entities": [fa, fb]}),
    )
    .unwrap();
    assert_eq!(r["selection"], json!([fa, fb]));
    // Anyone asking without naming a participant gets the human's.
    let r = call_live(&mut s, &mut live, None, "selection.get", json!({})).unwrap();
    assert_eq!(
        (&r["participant"], &r["selection"]),
        (&json!(human), &json!([fa, fb]))
    );
    // A reference that doesn't resolve is refused, never matched.
    let e = call_live(
        &mut s,
        &mut live,
        Some(&human),
        "selection.set",
        json!({"entities": ["p/a/0123456789abcdef0123456789abcdef"], "mode": "add"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound);
    // Editing keeps names, so the selection stays; deleting drops it.
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.edit",
        json!({"part": "p", "id": "a", "params": {"x": 2}}),
    )
    .unwrap();
    let sel = |s: &mut Session, live: &mut Live| {
        call_live(s, live, None, "selection.get", json!({})).unwrap()["selection"].clone()
    };
    assert_eq!(sel(&mut s, &mut live), json!([fa, fb]));
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.delete",
        json!({"part": "p", "id": "a"}),
    )
    .unwrap();
    assert_eq!(sel(&mut s, &mut live), json!([fb]));
    // Removing works even for references that no longer resolve.
    call_live(
        &mut s,
        &mut live,
        Some(&human),
        "selection.set",
        json!({"entities": [fa, fb], "mode": "remove"}),
    )
    .unwrap();
    assert_eq!(sel(&mut s, &mut live), json!([]));
    // Without a daemon there is no selection to change.
    let e = call(&mut s, "selection.set", json!({"entities": []})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
    let r = call(&mut s, "selection.get", json!({})).unwrap();
    assert_eq!(r, json!({"participant": null, "selection": []}));
}

/// The face of solid `b` of part `p` whose outward normal is `n`.
fn face_facing(s: &mut Session, n: [f64; 3]) -> String {
    let v = call(s, "inspect", json!({"part": "p", "feature": "b"})).unwrap();
    let face = v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let z = &f["surface"]["frame"]["z"];
            let k = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && (0..3).all(|i| (z[i].as_f64().unwrap() * k - n[i]).abs() < 1e-12)
        })
        .unwrap();
    format!("p/b/{}", face["name"].as_str().unwrap())
}

#[test]
fn cameras_restore_named_views_and_look_normal_to_faces() {
    let (dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 40, "y": 20, "z": 10},
               "placement": {"origin": [30, 30, 5]}}),
    )
    .unwrap();
    let mut live = Live::new();
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .clone();
    let me = Some(human.as_str().unwrap());
    let set = |s: &mut Session, live: &mut Live, p: Value| call_live(s, live, me, "camera.set", p);
    // Every cube direction frames the model.
    for (name, _) in crate::view::STANDARD_VIEWS {
        let r = set(&mut s, &mut live, json!({"view": name})).unwrap();
        assert!(r["camera"]["eye"].is_array(), "{name}");
    }
    // Looking at the box and the origin beside it.
    let camera = json!({"eye": ["120 mm", "-80 mm", "80 mm"], "target": ["20 mm", "20 mm", "5 mm"],
                        "up": [0, 0, 1], "projection": {"orthographic": {"height": "120 mm"}}});
    let mine = set(&mut s, &mut live, json!({"camera": camera})).unwrap()["camera"].clone();
    // An agent saves what the one human sees.
    let saved = call_live(
        &mut s,
        &mut live,
        None,
        "view.save",
        json!({"part": "p", "view": "detail"}),
    )
    .unwrap();
    assert_eq!(saved["camera"], mine);
    set(&mut s, &mut live, json!({"view": "iso"})).unwrap();
    // Restored as saved, bit for bit: the project's model is one part.
    let r = set(&mut s, &mut live, json!({"view": "detail"})).unwrap();
    assert_eq!(r["camera"], mine);
    let r = set(&mut s, &mut live, json!({"view": "detail", "part": "p"})).unwrap();
    assert_eq!(r["camera"], mine);
    // Framing entities from a named view keeps its direction.
    let top = face_facing(&mut s, [0.0, 0.0, 1.0]);
    let r = set(&mut s, &mut live, json!({"view": "detail", "fit": [top]})).unwrap();
    assert_eq!(r["camera"]["up"], mine["up"]);
    assert_ne!(r["camera"]["eye"], mine["eye"]);
    let e = set(&mut s, &mut live, json!({"view": "side"})).unwrap_err();
    assert_eq!(
        (e.code, e.details["views"].clone()),
        (Code::ViewNotFound, json!(["detail"]))
    );
    // Normal to the top: looking down, the long edge (along x) level.
    let r = set(&mut s, &mut live, json!({"normal_to": top})).unwrap();
    let c: Camera = serde_json::from_value(r["camera"].clone()).unwrap();
    let (right, _, forward) = c.basis();
    assert!((forward[2] + 1.0).abs() < 1e-12, "{forward:?}");
    assert!((right[0].abs() - 1.0).abs() < 1e-12, "{right:?}");
    // The participant's projection is kept.
    assert!(matches!(
        c.projection,
        crate::view::Projection::Orthographic { .. }
    ));
    // The front face (normal -y): looking along +y with z up.
    let front = face_facing(&mut s, [0.0, -1.0, 0.0]);
    let r = set(&mut s, &mut live, json!({"normal_to": front})).unwrap();
    let c: Camera = serde_json::from_value(r["camera"].clone()).unwrap();
    let (right, up, forward) = c.basis();
    assert!((forward[1] - 1.0).abs() < 1e-12 && (right[0] - 1.0).abs() < 1e-12);
    assert!((up[2] - 1.0).abs() < 1e-12, "{up:?}");
    let e = set(&mut s, &mut live, json!({"normal_to": "p/b"})).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    let e = set(
        &mut s,
        &mut live,
        json!({"normal_to": front, "view": "top"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::Usage);
    // A render restores the named view too, and draws the origin.
    let size = |v: Value| {
        let mut v = v;
        v["width"] = json!(320);
        v["height"] = json!(240);
        v
    };
    let named = render_pixels(dir.path(), s, size(json!({"view": "detail"})));
    let s = Session::open(dir.path()).unwrap();
    let again = render_pixels(dir.path(), s, size(json!({"camera": camera})));
    assert_eq!(named, again);
    let s = Session::open(dir.path()).unwrap();
    let with_origin = render_pixels(
        dir.path(),
        s,
        size(json!({"view": "detail", "origin": true})),
    );
    assert_ne!(with_origin, named);
    let red = |px: &[[u8; 3]]| {
        px.iter()
            .filter(|p| p[0] > 150 && p[1] < 90 && p[2] < 90)
            .count()
    };
    assert!(
        red(&with_origin) > red(&named),
        "the x axis is drawn red: {} against {}",
        red(&with_origin),
        red(&named)
    );
}

/// #1275: a participant turns about what it names, resolved by the daemon.
#[test]
fn a_participant_rotates_about_what_it_names() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "id": "c", "params": {"radius": 3, "height": 8},
               "placement": {"origin": [10, 0, 0]}}),
    )
    .unwrap();
    let mut live = Live::new();
    let me = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let me_id = me.clone();
    let me = Some(me.as_str());
    let set = |s: &mut Session, live: &mut Live, p: Value| call_live(s, live, me, "camera.set", p);
    let faces = call(&mut s, "inspect", json!({"part": "p", "feature": "c"})).unwrap()["bodies"][0]
        ["faces"]
        .clone();
    let face = |ty: &str, z: Option<f64>| {
        let f = faces
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["surface"]["type"] == ty
                    && z.is_none_or(|z| f["surface"]["frame"]["origin"][2].as_f64() == Some(z))
            })
            .unwrap();
        format!("p/c/{}", f["name"].as_str().unwrap())
    };
    let camera = json!({"eye": ["0 mm", "-100 mm", "50 mm"], "target": [0, 0, 0],
                        "up": [0, 0, 1], "projection": {"perspective": {"fov_deg": 30}}});
    let held = set(&mut s, &mut live, json!({"camera": camera})).unwrap()["camera"].clone();
    // The cylinder's side: its axis through its centre. Alone, the camera
    // stays where it was.
    let side = face("cylinder", None);
    let r = set(&mut s, &mut live, json!({"orbit_about": side})).unwrap();
    assert_eq!(r["camera"], held);
    let a = &r["orbit_about"];
    assert_eq!(a["ref"], side.as_str());
    let close =
        |v: &Value, w: [f64; 3]| (0..3).all(|k| (v[k].as_f64().unwrap() - w[k]).abs() < 1e-12);
    assert!(
        close(&a["point_m"], [0.01, 0.0, 0.0]) && close(&a["axis"], [0.0, 0.0, 1.0]),
        "{a}"
    );
    // Everyone sees it.
    let p = call_live(&mut s, &mut live, None, "participant.list", json!({})).unwrap();
    assert!(p.to_string().contains("orbit_about"), "{p}");
    // The top: its box's middle as a point.
    let top = face("plane", Some(0.008));
    let a = set(&mut s, &mut live, json!({"orbit_about": top})).unwrap()["orbit_about"].clone();
    assert!(
        close(&a["point_m"], [0.01, 0.0, 0.008]) && a.get("axis").is_none(),
        "{a}"
    );
    // A world axis through a point given as quantities.
    let a = set(
        &mut s,
        &mut live,
        json!({"orbit_about": {"at": ["5 mm", 0, 0], "axis": [0, 2, 0]}}),
    )
    .unwrap()["orbit_about"]
        .clone();
    assert!(
        close(&a["point_m"], [0.005, 0.0, 0.0]) && close(&a["axis"], [0.0, 1.0, 0.0]),
        "{a}"
    );
    assert!(a.get("ref").is_none());
    // Refusals change nothing: a whole solid, a zero axis.
    for bad in [json!("p/c"), json!({"at": [0, 0, 0], "axis": [0, 0, 0]})] {
        let e = set(&mut s, &mut live, json!({"orbit_about": bad})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{bad}");
    }
    let r = set(&mut s, &mut live, json!({"view": "front"})).unwrap();
    assert!(
        close(&r["orbit_about"]["point_m"], [0.005, 0.0, 0.0]),
        "absent keeps it"
    );
    // null clears it.
    let r = set(&mut s, &mut live, json!({"orbit_about": null})).unwrap();
    assert_eq!(r["orbit_about"], Value::Null);
    // Taken from an entity, it follows it through an agent's rebuild,
    // and goes when the entity does, as a selection's entries do.
    set(&mut s, &mut live, json!({"orbit_about": top})).unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.edit",
        json!({"part": "p", "id": "c", "params": {"height": 12}}),
    )
    .unwrap();
    let r = call_live(
        &mut s,
        &mut live,
        me,
        "camera.get",
        json!({"participant": me_id}),
    )
    .unwrap();
    let a = &r["orbit_about"];
    assert!(close(&a["point_m"], [0.01, 0.0, 0.012]), "{r}");
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.delete",
        json!({"part": "p", "id": "c"}),
    )
    .unwrap();
    let r = call_live(
        &mut s,
        &mut live,
        me,
        "camera.get",
        json!({"participant": me_id}),
    )
    .unwrap();
    assert_eq!(r["orbit_about"], Value::Null, "{r}");
}

#[test]
fn cameras_highlights_and_status() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 5}}),
    )
    .unwrap();
    let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    let face = format!(
        "p/s/{}",
        v["bodies"][0]["faces"][0]["name"].as_str().unwrap()
    );
    let mut live = Live::new();
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .clone();
    let me = Some(human.as_str().unwrap());
    let camera = json!({"eye": [0, "-100 mm", 0], "target": [0, 0, 0], "up": [0, 0, 1],
                        "projection": {"perspective": {"fov_deg": 30}}});
    let r = call_live(
        &mut s,
        &mut live,
        me,
        "camera.set",
        json!({"camera": camera}),
    )
    .unwrap();
    assert_eq!(r["camera"]["eye"], json!([0.0, -0.1, 0.0]));
    // Framing a face keeps the direction and looks at the face's box.
    let set = |s: &mut Session, live: &mut Live, p: Value| call_live(s, live, me, "camera.set", p);
    let r = set(&mut s, &mut live, json!({"fit": [face]})).unwrap();
    let (eye, target) = (&r["camera"]["eye"], &r["camera"]["target"]);
    assert!(eye[1].as_f64().unwrap() < target[1].as_f64().unwrap());
    assert!(target[2].as_f64().unwrap().abs() < 1e-3);
    let r = set(&mut s, &mut live, json!({"view": "top"})).unwrap();
    assert_eq!(r["camera"]["up"], json!([0.0, 1.0, 0.0]));
    // The participant's projection is kept.
    assert_eq!(r["camera"]["projection"]["perspective"]["fov_deg"], 30.0);
    let e = set(&mut s, &mut live, json!({"view": "top", "camera": camera})).unwrap_err();
    assert_eq!(e.code, Code::Usage);
    let r = set(&mut s, &mut live, json!({"camera": camera})).unwrap();
    assert_eq!(r["camera"]["eye"], json!([0.0, -0.1, 0.0]));
    let r = call_live(&mut s, &mut live, None, "camera.get", json!({})).unwrap();
    assert_eq!(
        (&r["participant"], &r["camera"]["eye"]),
        (&human, &json!([0.0, -0.1, 0.0]))
    );
    // An agent (no hello) highlights and reports status as itself.
    let r = call_live(
        &mut s,
        &mut live,
        None,
        "highlight.set",
        json!({"entities": [face], "style": "pending", "label": "next"}),
    )
    .unwrap();
    assert_eq!(
        r["highlights"],
        json!([{"style": "pending", "label": "next", "entities": [face]}])
    );
    let agent = r["participant"].clone();
    assert_ne!(agent, human);
    let r = call_live(
        &mut s,
        &mut live,
        None,
        "activity.set",
        json!({"status": "measuring", "entities": [face]}),
    )
    .unwrap();
    assert_eq!(
        r["status"],
        json!({"text": "measuring", "entities": [face]})
    );
    let list = call_live(&mut s, &mut live, None, "participant.list", json!({})).unwrap();
    let a = list["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == agent)
        .unwrap()
        .clone();
    assert_eq!(a["status"]["text"], "measuring");
    assert_eq!(a["highlights"][0]["label"], "next");
    let r = call_live(&mut s, &mut live, None, "highlight.clear", json!({})).unwrap();
    assert_eq!(r["highlights"], json!([]));
    for (method, params) in [
        ("camera.set", json!({"camera": camera})),
        ("highlight.set", json!({"entities": [face]})),
        ("highlight.clear", json!({})),
        ("activity.set", json!({"status": "x"})),
    ] {
        let e = call(&mut s, method, params).unwrap_err();
        assert_eq!(e.code, Code::NoLiveSession, "{method}");
    }
    let r = call(&mut s, "camera.get", json!({})).unwrap();
    assert_eq!(
        r,
        json!({"participant": null, "camera": null, "orbit_about": null})
    );
}

#[test]
fn an_agent_puts_the_human_into_a_compare() {
    use crate::git::tests::git;
    let (dir, mut s) = fresh();
    let mut live = Live::new();
    let e = call_live(
        &mut s,
        &mut live,
        None,
        "compare.set",
        json!({"rev": "HEAD"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotAGitRepo);
    git(dir.path(), &["init", "-q", "-b", "main"]);
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "start"]);
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human", "name": "Dana"}),
    )
    .unwrap()["participant"]
        .clone();
    // An agent (no hello) sets it: it goes to the one human.
    let set =
        |s: &mut Session, live: &mut Live, p: Value| call_live(s, live, None, "compare.set", p);
    let r = set(&mut s, &mut live, json!({"rev": "main"})).unwrap();
    assert_eq!(r["participant"], human);
    assert_eq!(r["compare"]["rev"], "main");
    let commit = r["compare"]["commit"].as_str().unwrap().to_owned();
    assert_eq!(commit.len(), 40);
    let r = call_live(&mut s, &mut live, None, "compare.get", json!({})).unwrap();
    assert_eq!(
        r,
        json!({"participant": human, "compare": {"rev": "main", "commit": commit}})
    );
    let list = call_live(&mut s, &mut live, None, "participant.list", json!({})).unwrap();
    let of = |id: &Value| {
        list["participants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == *id)
            .unwrap()["compare"]
            .clone()
    };
    assert_eq!(of(&human), json!({"rev": "main"}));
    // Revisions that don't resolve, and the working files, are refused;
    // the compare stays as it was.
    for (p, code) in [
        (json!({"rev": "nowhere"}), Code::RevNotFound),
        (json!({"rev": "working"}), Code::InvalidParam),
        (json!({}), Code::Usage),
        (json!({"rev": "HEAD", "off": true}), Code::Usage),
        (
            json!({"off": true, "participant": "p-ffffffff"}),
            Code::NotFound,
        ),
    ] {
        let e = set(&mut s, &mut live, p.clone()).unwrap_err();
        assert_eq!(e.code, code, "{p}");
    }
    let r = call_live(&mut s, &mut live, None, "compare.get", json!({})).unwrap();
    assert_eq!(r["compare"]["rev"], "main");
    // Named, the agent compares itself; off ends the human's.
    let r = set(
        &mut s,
        &mut live,
        json!({"rev": "HEAD", "participant": human}),
    )
    .unwrap();
    assert_eq!(r["compare"]["rev"], "HEAD");
    let r = set(&mut s, &mut live, json!({"off": true})).unwrap();
    assert_eq!(r, json!({"participant": human, "compare": null}));
    // Without a daemon nobody compares.
    let e = call(&mut s, "compare.set", json!({"rev": "HEAD"})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
    let r = call(&mut s, "compare.get", json!({})).unwrap();
    assert_eq!(r, json!({"participant": null, "compare": null}));
}

/// `view.follow` (#812): an agent asks the one human's window to follow
/// it; named, another; off stops it; nobody follows themselves; whoever
/// leaves is let go; without a daemon there is no window.
#[test]
fn an_agent_asks_a_window_to_follow_it() {
    let (_dir, mut s) = fresh();
    let mut live = Live::new();
    let agent = live.hello(live::Kind::Agent, None, None).unwrap();
    let other = live
        .hello(live::Kind::Agent, Some("reviewer"), None)
        .unwrap();
    let follow = |s: &mut Session, live: &mut Live, p: Value| {
        call_live(s, live, Some(&agent), "view.follow", p)
    };
    // No human: the agent's own window, which can't follow itself.
    let e = follow(&mut s, &mut live, json!({})).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    let human = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let r = follow(&mut s, &mut live, json!({})).unwrap();
    assert_eq!(r, json!({"participant": human, "following": agent}));
    assert_eq!(
        live.get(&human).unwrap().to_json()["following"],
        json!(agent)
    );
    let r = follow(&mut s, &mut live, json!({"follow": "reviewer"})).unwrap();
    assert_eq!(r["following"], json!(other));
    let r = follow(&mut s, &mut live, json!({"off": true})).unwrap();
    assert_eq!(r, json!({"participant": human, "following": null}));
    for (p, code) in [
        (json!({"follow": "nobody"}), Code::NotFound),
        (json!({"follow": "reviewer", "off": true}), Code::Usage),
        (json!({"follow": human}), Code::InvalidParam),
        (json!({"participant": "p-ffffffff"}), Code::NotFound),
    ] {
        let e = follow(&mut s, &mut live, p.clone()).unwrap_err();
        assert_eq!(e.code, code, "{p}");
    }
    // Whoever leaves is let go.
    follow(&mut s, &mut live, json!({"follow": "reviewer"})).unwrap();
    assert!(!live.goodbye(&other));
    live.expire(std::time::Instant::now() + live::AGENT_EXPIRY);
    assert_eq!(live.get(&human).unwrap().view.following, None);
    let e = call(&mut s, "view.follow", json!({})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
}

#[test]
fn the_log_records_changes_and_who_made_them() {
    let (dir, mut s) = with_part();
    let mut live = Live::new();
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human", "name": "Dana"}),
    )
    .unwrap()["participant"]
        .clone();
    // A person's window writes the model in Direct edit.
    call_live(
        &mut s,
        &mut live,
        human.as_str(),
        "participant.mode",
        json!({"mode": "edit"}),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        human.as_str(),
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 1}}),
    )
    .unwrap();
    // Reads and refused writes aren't logged.
    call_live(&mut s, &mut live, None, "part.list", json!({})).unwrap();
    call_live(&mut s, &mut live, None, "part.create", json!({"part": "p"})).unwrap_err();
    // An edit behind the daemon's back is logged as external.
    let mut other = Session::open(dir.path()).unwrap();
    call(
        &mut other,
        "feature.edit",
        json!({"part": "p", "id": "s", "params": {"radius": 2}}),
    )
    .unwrap();
    call_live(&mut s, &mut live, None, "part.list", json!({})).unwrap();
    let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
    let e = log["entries"].as_array().unwrap();
    assert_eq!(e.len(), 2);
    assert_eq!(e[0]["kind"], "change");
    assert_eq!(e[0]["method"], "feature.add");
    assert_eq!(e[0]["participant"]["name"], "Dana");
    assert_eq!(e[0]["params"]["id"], "s");
    assert_eq!(
        e[0]["files"],
        json!([{"path": "parts/p/features/s.json", "change": "created"},
               {"path": "parts/p/part.json", "change": "modified"}])
    );
    assert_eq!(e[1]["kind"], "external");
    assert_eq!(e[1]["participant"], Value::Null);
    assert_eq!(
        e[1]["files"],
        json!([{"path": "parts/p/features/s.json", "change": "modified"}])
    );
    let page = call_live(&mut s, &mut live, None, "activity.log", json!({"limit": 1})).unwrap();
    assert_eq!(page["entries"][0]["seq"], e[1]["seq"]);
    let r = call(&mut s, "activity.log", json!({})).unwrap();
    assert_eq!(r, json!({"entries": []}));
}

#[test]
fn undo_and_redo_go_through_the_files() {
    let (dir, mut s) = with_part();
    let mut live = Live::new();
    let human = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "human"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let h = Some(human.as_str());
    // A person's window writes the model in Direct edit.
    call_live(
        &mut s,
        &mut live,
        h,
        "participant.mode",
        json!({"mode": "edit"}),
    )
    .unwrap();
    let radius = |s: &mut Session| {
        call(s, "feature.show", json!({"part": "p", "id": "s"}))
            .map(|v| v["params"]["radius"]["value"].clone())
    };
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 1}}),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        h,
        "feature.edit",
        json!({"part": "p", "id": "s", "params": {"radius": 2}}),
    )
    .unwrap();
    // The human undoes their own edit, then redoes it.
    let r = call_live(&mut s, &mut live, h, "undo", json!({})).unwrap();
    assert_eq!(r["entry"]["kind"], "undo");
    assert_eq!(radius(&mut s).unwrap(), "1 mm");
    assert!(r["revisions"]["p"].is_string());
    let e = call_live(&mut s, &mut live, h, "undo", json!({})).unwrap_err();
    assert_eq!(e.code, Code::NothingToUndo);
    call_live(&mut s, &mut live, h, "redo", json!({})).unwrap();
    assert_eq!(radius(&mut s).unwrap(), "2 mm");
    let e = call_live(&mut s, &mut live, h, "redo", json!({})).unwrap_err();
    assert_eq!(e.code, Code::NothingToUndo);
    // A redo can itself be undone.
    call_live(&mut s, &mut live, h, "undo", json!({})).unwrap();
    assert_eq!(radius(&mut s).unwrap(), "1 mm");
    call_live(&mut s, &mut live, h, "redo", json!({})).unwrap();
    // The agent can't undo its add while the human's edit stands on
    // top of it, by default or by number.
    let e = call_live(&mut s, &mut live, None, "undo", json!({})).unwrap_err();
    assert_eq!(e.code, Code::UndoConflict);
    assert_eq!(e.details["files"], json!(["parts/p/features/s.json"]));
    let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
    let add = log["entries"][0]["seq"].as_u64().unwrap();
    let e = call_live(&mut s, &mut live, None, "undo", json!({"entry": add})).unwrap_err();
    assert_eq!(e.code, Code::UndoConflict);
    // An edit behind the daemon's back can't be undone, and blocks
    // undoing what it overwrote.
    let mut other = Session::open(dir.path()).unwrap();
    call(
        &mut other,
        "feature.edit",
        json!({"part": "p", "id": "s", "params": {"radius": 3}}),
    )
    .unwrap();
    call_live(&mut s, &mut live, None, "part.list", json!({})).unwrap();
    let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
    let entries = log["entries"].as_array().unwrap();
    let external = entries.last().unwrap()["seq"].as_u64().unwrap();
    let e = call_live(&mut s, &mut live, None, "undo", json!({"entry": external})).unwrap_err();
    assert_eq!(e.code, Code::NothingToUndo);
    let e = call_live(&mut s, &mut live, h, "undo", json!({})).unwrap_err();
    assert_eq!(e.code, Code::UndoConflict);
    // Undoing a part's creation removes its folder too.
    call_live(&mut s, &mut live, None, "part.create", json!({"part": "q"})).unwrap();
    assert!(dir.path().join("parts/q").is_dir());
    call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
    assert!(!dir.path().join("parts/q").exists());
    // Undoing a deletion brings every file back.
    call_live(&mut s, &mut live, None, "part.delete", json!({"part": "p"})).unwrap();
    call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
    assert_eq!(radius(&mut s).unwrap(), "3 mm");
    let e = call(&mut s, "undo", json!({})).unwrap_err();
    assert_eq!(e.code, Code::NoLiveSession);
}

#[test]
fn setting_a_preference_tells_subscribers() {
    crate::config::tests::with_config(|_| {
        let (_dir, mut s) = fresh();
        let mut live = Live::new();
        let sub = live.hub.subscribe("p-x", &[Topic::Project]);
        call_live(
            &mut s,
            &mut live,
            None,
            "config.set",
            json!({"key": "daemon.poll_ms", "value": 100}),
        )
        .unwrap();
        assert_eq!(live.poll_ms, 100);
        live.hub.send(Topic::Project, "marker", &json!({}));
        let got = drain(&sub);
        assert_eq!(got[0].0, "config.changed");
        assert_eq!(
            got[0].1,
            json!({"key": "daemon.poll_ms", "scope": "user", "value": 100, "default": false})
        );
        // A project setting is logged like any file change; a
        // preference isn't in the project, so it isn't.
        call_live(
            &mut s,
            &mut live,
            None,
            "config.set",
            json!({"key": "default_unit", "value": "cm"}),
        )
        .unwrap();
        let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
        let e = log["entries"].as_array().unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(
            e[0]["files"],
            json!([{"path": "ryucad.json", "change": "modified"}])
        );
    });
}

#[test]
fn setting_the_unit_keeps_the_project_id() {
    crate::config::tests::with_config(|_| {
        let (dir, mut s) = fresh();
        let id = crate::doc::id::ProjectId::from_bytes([9; 16]);
        let m = Manifest {
            project: Some(id.clone()),
            ..Manifest::new(Unit::Mm)
        };
        write_json(&dir.path().join(MANIFEST), &m.to_json()).unwrap();
        call(
            &mut s,
            "config.set",
            json!({"key": "default_unit", "value": "in"}),
        )
        .unwrap();
        let text = fs::read_to_string(dir.path().join(MANIFEST)).unwrap();
        assert_eq!(
            crate::doc::canonical::parse(&text).unwrap(),
            json!({"default_unit": "in", "format": 2, "kind": "ryucad.project",
                   "project": id})
        );
        assert_eq!(s.project().manifest.project, Some(id));
    });
}

#[test]
fn editing_one_feature_meshes_one_body() {
    crate::config::tests::with_config(|_| {
        let (_dir, mut s) = with_part();
        for (id, r) in [("a", 1), ("b", 2)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": r}}),
            )
            .unwrap();
        }
        let m = call(
            &mut s,
            "mesh.get",
            json!({"part": "p", "quality": "coarse"}),
        )
        .unwrap();
        assert_eq!(m["quality"], "coarse");
        assert_eq!(m["bodies"][1]["feature"], "b");
        assert_eq!(s.caches().meshes().len(), 2);
        call(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "a", "params": {"radius": 3}}),
        )
        .unwrap();
        let again = call(
            &mut s,
            "mesh.get",
            json!({"part": "p", "quality": "coarse"}),
        )
        .unwrap();
        assert_eq!(s.caches().meshes().len(), 3);
        assert_eq!(again["bodies"][1], m["bodies"][1]);
        assert_ne!(again["bodies"][0]["hash"], m["bodies"][0]["hash"]);
        // The user's display quality is the default.
        let v = call(&mut s, "mesh.get", json!({"part": "p", "feature": "b"})).unwrap();
        assert_eq!(
            (v["quality"].as_str(), v["bodies"].as_array().unwrap().len()),
            (Some("normal"), 1)
        );
        let e = call(&mut s, "mesh.get", json!({"part": "p", "feature": "z"})).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    });
}

#[test]
fn meshes_are_made_before_the_lock_is_taken() {
    crate::config::tests::with_config(|_| {
        let (dir, s) = with_part();
        let mut slot = Some(s);
        for (id, r) in [("a", 1), ("b", 2)] {
            call(
                slot.as_mut().unwrap(),
                "feature.add",
                json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": r}}),
            )
            .unwrap();
        }
        let req = |rev: Option<&str>| {
            Request::from_rpc(
                "mesh.get",
                Some(
                    json!({"part": "p", "quality": "coarse", "transfer": "binary",
                            "rev": rev}),
                ),
            )
            .unwrap()
        };
        // A revision's meshes are made under the lock, as before.
        assert!(prepare(&mut slot, &req(Some("HEAD"))).is_none());
        let job = prepare(&mut slot, &req(None)).expect("two meshes to make");
        let put = job();
        let s = slot.as_mut().unwrap();
        assert_eq!(s.caches().meshes().len(), 0);
        put(s);
        assert_eq!(s.caches().meshes().len(), 2);
        assert!(prepare(&mut slot, &req(Some("working"))).is_none());
        // The answer is the one a session that meshed itself gives.
        let mut a = handle_safely(&mut slot, None, None, dir.path(), req(None)).unwrap();
        assert_eq!(slot.as_ref().unwrap().caches().meshes().len(), 2);
        *slot.as_mut().unwrap().caches_mut().meshes_mut() = mesh::Cache::default();
        let mut b = handle_safely(&mut slot, None, None, dir.path(), req(None)).unwrap();
        assert_eq!(a.result["binary"]["encoding"], mesh::ENCODING);
        let bytes = a.binary.take().unwrap();
        assert_eq!(Some(&bytes), b.binary.take().as_ref());
        assert_eq!(a.result, b.result);
        // `compact` answers the same meshes as `ryucad.mesh.2`, smaller.
        let compact = Request::from_rpc(
            "mesh.get",
            Some(json!({"part": "p", "quality": "coarse", "transfer": "compact"})),
        )
        .unwrap();
        let c = handle_safely(&mut slot, None, None, dir.path(), compact).unwrap();
        assert_eq!(c.result["binary"]["encoding"], mesh::COMPACT);
        let small = c.binary.unwrap();
        assert!(small.len() < bytes.len());
        let (one, two) = (mesh::decode(&bytes).unwrap(), mesh::decode(&small).unwrap());
        assert_eq!(one.len(), two.len());
        for (x, y) in one.iter().zip(&two) {
            let (x, y) = (x.mesh.as_ref().unwrap(), y.mesh.as_ref().unwrap());
            assert_eq!((&x.positions, &x.triangles), (&y.positions, &y.triangles));
        }
    });
}

/// #801: a part's `mesh.get` takes several of its solids in
/// `features`, so the window asks for a part's bodies by the batch and
/// the daemon meshes them side by side, outside its lock.
#[test]
fn a_parts_mesh_get_takes_several_solids() {
    crate::config::tests::with_config(|_| {
        let (_dir, s) = with_part();
        let mut slot = Some(s);
        for (id, r) in [("a", 1), ("b", 2), ("c", 3)] {
            call(
                slot.as_mut().unwrap(),
                "feature.add",
                json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": r}}),
            )
            .unwrap();
        }
        let v = call(
            slot.as_mut().unwrap(),
            "mesh.get",
            json!({"part": "p", "features": ["a", "c"], "quality": "coarse"}),
        )
        .unwrap();
        let got: Vec<&str> = v["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["feature"].as_str().unwrap())
            .collect();
        assert_eq!(got, ["a", "c"]);
        // Made together before the lock, as an assembly's are.
        let req = Request::from_rpc(
            "mesh.get",
            Some(
                json!({"part": "p", "features": ["a", "b"], "quality": "normal",
                        "transfer": "compact"}),
            ),
        )
        .unwrap();
        let job = prepare(&mut slot, &req).expect("two meshes to make");
        let put = job();
        let s = slot.as_mut().unwrap();
        let before = s.caches().meshes().len();
        put(s);
        assert_eq!(s.caches().meshes().len(), before + 2);
        // A name that isn't a solid is refused, as with `feature`.
        let e = call(
            slot.as_mut().unwrap(),
            "mesh.get",
            json!({"part": "p", "features": ["a", "nope"]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
    });
}

#[test]
fn a_repair_is_logged_and_can_be_undone() {
    let (dir, mut s) = with_part();
    let mut live = Live::new();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "a", "params": {"radius": 1}}),
    )
    .unwrap();
    let text = fs::read_to_string(dir.path().join("parts/p/features/a.json")).unwrap();
    fs::write(dir.path().join("parts/p/features/b.json"), text).unwrap();
    let r = call_live(&mut s, &mut live, None, "doctor", json!({})).unwrap();
    let adopt = r["issues"][0]["repairs"][0]["id"].clone();
    assert!(adopt.as_str().unwrap().starts_with("orphan_feature:adopt:"));
    call_live(
        &mut s,
        &mut live,
        None,
        "doctor.repair",
        json!({"repairs": [adopt]}),
    )
    .unwrap();
    assert_eq!(
        s.project()
            .part(&part_id("p").unwrap())
            .unwrap()
            .order()
            .len(),
        2
    );
    let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
    let last = log["entries"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["method"], "doctor.repair");
    call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
    assert_eq!(
        s.project()
            .part(&part_id("p").unwrap())
            .unwrap()
            .order()
            .len(),
        1
    );
}

#[test]
fn a_label_made_official_is_news() {
    use crate::assembly::tests::{place_in, released};
    use crate::git::tests::git;
    let (dir, mut s) = released();
    let r = dir.path();
    call(&mut s, "release.propose", json!({"part": "bolt"})).unwrap();
    place_in(r, "frame", "b", "bolt", json!({"label": "B"}), [0.0; 3]);
    let mut live = Live::new();
    let mut slot = Some(s);
    settle(&mut slot, &mut live, r);
    let sub = live.hub.subscribe("p-x", &[Topic::Model]);
    let mark = |live: &mut Live| live.hub.send(Topic::Model, "marker", &json!({}));
    // The first watched tick keys assemblies by their results; the
    // next has nothing to say.
    tick(&mut slot, &mut live, r);
    mark(&mut live);
    drain(&sub);
    tick(&mut slot, &mut live, r);
    mark(&mut live);
    assert!(drain(&sub).is_empty());
    // No file the session reads changes; the release branch does.
    git(r, &["add", "."]);
    git(r, &["commit", "-q", "-m", "bolt B"]);
    tick(&mut slot, &mut live, r);
    mark(&mut live);
    let got = drain(&sub);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, "model.changed");
    let frame = got[0].1["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["part"] == "frame")
        .unwrap()
        .clone();
    let b = frame["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "b")
        .unwrap()
        .clone();
    assert_eq!(b["instance"]["pin"]["official"], true, "{b}");
}

#[test]
fn subscribers_hear_of_project_parameters_nothing_reads() {
    let (dir, s) = with_part();
    let mut live = Live::new();
    let mut slot = Some(s);
    settle(&mut slot, &mut live, dir.path());
    let sub = live.hub.subscribe("p-x", &[Topic::Model, Topic::Project]);
    let mark = |live: &mut Live| live.hub.send(Topic::Model, "marker", &json!({}));
    let mut s = slot.take().unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "param.set",
        json!({"scope": "project", "parameters": {"spare": "2 mm"}}),
    )
    .unwrap();
    crate::server::flush(&mut live, &mut s);
    mark(&mut live);
    let got = drain(&sub);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, "project.changed");
    assert_eq!(got[0].1["parameters"], json!({"spare": "2 mm"}));
}

#[test]
fn subscribers_hear_of_model_changes_once() {
    let (dir, s) = with_part();
    let mut live = Live::new();
    let mut slot = Some(s);
    // Changes from before the subscription aren't news.
    settle(&mut slot, &mut live, dir.path());
    let sub = live.hub.subscribe("p-x", &[Topic::Model, Topic::Project]);
    let mark = |live: &mut Live| live.hub.send(Topic::Model, "marker", &json!({}));
    let mut s = slot.take().unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 1}}),
    )
    .unwrap();
    crate::server::flush(&mut live, &mut s);
    mark(&mut live);
    let got = drain(&sub);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "model.changed");
    let part = &got[0].1["parts"][0];
    assert_eq!(part["features"][0]["id"], "s");
    assert_eq!(part["features"][0]["ok"], true);
    // Nothing changed: nothing is sent.
    call_live(&mut s, &mut live, None, "part.list", json!({})).unwrap();
    crate::server::flush(&mut live, &mut s);
    let mut slot = Some(s);
    tick(&mut slot, &mut live, dir.path());
    mark(&mut live);
    assert!(drain(&sub).is_empty());
    // An edit behind the daemon's back is found by the tick.
    let mut other = Session::open(dir.path()).unwrap();
    call(
        &mut other,
        "feature.edit",
        json!({"part": "p", "id": "s", "params": {"radius": 2}}),
    )
    .unwrap();
    tick(&mut slot, &mut live, dir.path());
    mark(&mut live);
    let got = drain(&sub);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "model.changed");
    // A deleted part is reported as removed.
    call(&mut other, "part.delete", json!({"part": "p"})).unwrap();
    tick(&mut slot, &mut live, dir.path());
    mark(&mut live);
    let got = drain(&sub);
    assert_eq!(got[0].0, "project.changed");
    assert_eq!(got[0].1["parts"], json!([]));
    assert_eq!(got[1].1["removed"], json!(["p"]));
}

/// ryucad 25.B: the window fetches an inserted solid's mesh by its key,
/// one body per request as it fetches any solid's.
#[test]
fn mesh_get_takes_an_inserted_solids_key() {
    let (_dir, mut s) = crate::insert::tests::boarded();
    let all = call(&mut s, "mesh.get", json!({"part": "enclosure"})).unwrap();
    let u1 = all["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["feature"] == "pcb/u1")
        .cloned()
        .unwrap_or_else(|| panic!("{all}"));
    let one = call(
        &mut s,
        "mesh.get",
        json!({"part": "enclosure", "feature": "pcb/u1"}),
    )
    .unwrap();
    assert_eq!(one["bodies"].as_array().unwrap().len(), 1, "{one}");
    assert_eq!(one["bodies"][0]["feature"], "pcb/u1");
    assert_eq!(one["bodies"][0]["hash"], u1["hash"]);
    // A key below a feature that inserts nothing is refused, by name.
    let e = call(
        &mut s,
        "mesh.get",
        json!({"part": "enclosure", "feature": "nothing/u1"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound, "{e:?}");
}

/// ryucad 25.B: a deleted solid isn't the model's, but `mesh.get` with
/// `before` meshes it as that feature read it: a delete's ghost.
#[test]
fn mesh_get_before_meshes_a_deleted_solid_as_its_delete_read_it() {
    let (_dir, mut s) = crate::insert::tests::boarded();
    let shown = call(
        &mut s,
        "mesh.get",
        json!({"part": "enclosure", "feature": "pcb/u1"}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "enclosure", "type": "delete_body", "id": "d", "solids": ["pcb/u1"]}),
    )
    .unwrap();
    let all = call(&mut s, "mesh.get", json!({"part": "enclosure"})).unwrap();
    assert!(
        all["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["feature"] != "pcb/u1"),
        "{all}"
    );
    let ghost = call(
        &mut s,
        "mesh.get",
        json!({"part": "enclosure", "feature": "pcb/u1", "before": "d"}),
    )
    .unwrap();
    assert_eq!(ghost["bodies"][0]["feature"], "pcb/u1", "{ghost}");
    assert_eq!(ghost["bodies"][0]["hash"], shown["bodies"][0]["hash"]);
    // The window asks for it compact, as bytes.
    let req = Request::from_rpc(
        "mesh.get",
        Some(
            json!({"part": "enclosure", "feature": "pcb/u1", "before": "d", "transfer": "compact"}),
        ),
    )
    .unwrap();
    let a = answer_live(&mut s, None, None, req).unwrap();
    let bodies = mesh::decode(&a.binary.expect("bytes")).unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].feature, "pcb/u1");
    // `before` meshes one solid: beside `flat` or `features` it is refused
    // by name, by JSON and as bytes alike, never ignored.
    for extra in [json!({"flat": ""}), json!({"features": ["lid"]})] {
        for transfer in [None, Some("compact")] {
            let mut params = json!({"part": "enclosure", "feature": "pcb/u1", "before": "d"});
            for (k, v) in extra.as_object().unwrap() {
                params[k] = v.clone();
            }
            if let Some(t) = transfer {
                params["transfer"] = json!(t);
            }
            let req = Request::from_rpc("mesh.get", Some(params.clone())).unwrap();
            let e = match answer_live(&mut s, None, None, req) {
                Err(e) => e,
                Ok(_) => panic!("{params}: answered"),
            };
            assert_eq!(
                (e.code, &e.details["param"]),
                (Code::InvalidParam, &json!("before")),
                "{params}: {e:?}"
            );
        }
    }
    // `before` needs the solid it reads, and a feature of the part.
    for (params, code) in [
        (
            json!({"part": "enclosure", "before": "d"}),
            Code::InvalidParam,
        ),
        (
            json!({"part": "enclosure", "feature": "pcb/u1", "before": "nope"}),
            Code::NotFound,
        ),
    ] {
        let e = call(&mut s, "mesh.get", params.clone()).unwrap_err();
        assert_eq!(e.code, code, "{params}: {e:?}");
    }
}

#[test]
fn renders_draw_thread_rings_unless_told_not_to() {
    let (_dir, mut s) = crate::hole::tests::drilled();
    crate::hole::tests::put(
        &mut s,
        "h",
        json!({"format": 23, "points": ["p1"], "form": "simple",
               "thread": {"standard": "iso_metric", "size": "M3"}, "depth": "through_all"}),
    );
    let png = |s: &mut Session, threads: bool| {
        let p = json!({"part": "p", "width": 200, "height": 150, "threads": threads});
        let a = answer_live(s, None, None, Request::from_rpc("render", Some(p)).unwrap()).unwrap();
        a.binary.unwrap()
    };
    let with = png(&mut s, true);
    assert_ne!(with, png(&mut s, false));
    // A part with no tapped hole renders the same either way.
    crate::hole::tests::put(
        &mut s,
        "h",
        json!({"points": ["p1"], "form": "simple", "diameter": 3, "depth": "through_all"}),
    );
    assert_eq!(png(&mut s, true), png(&mut s, false));
}

#[test]
fn following_patterns_are_written_shown_and_edited() {
    use crate::places::tests::{must, tray};
    let (dir, mut s) = tray();
    let r = must(
        &mut s,
        "feature.add",
        json!({"part": "pack", "type": "instance_pattern",
        "id": "bolts", "instances": ["bolt-0"], "form": "feature", "on": "pack/lid/row"}),
    );
    assert_eq!(
        r["feature"]["on"],
        json!({"instance": ["lid"], "feature": "row", "text": "pack/lid/row"})
    );
    let file = std::fs::read_to_string(dir.path().join("parts/pack/features/bolts.json")).unwrap();
    assert!(file.contains("\"format\": 24"), "{file}");
    // From and points, given and taken away; a new form keeps only its own.
    let r = must(
        &mut s,
        "feature.edit",
        json!({"part": "pack", "id": "bolts", "from": "p2"}),
    );
    assert_eq!(r["feature"]["from"], "p2");
    let r = must(
        &mut s,
        "feature.edit",
        json!({"part": "pack", "id": "bolts", "form": "points",
        "on": "pack/lid/layout", "points": ["p1", "p5"], "from": ""}),
    );
    assert_eq!(
        (
            r["feature"]["form"].as_str(),
            r["feature"]["from"].is_null()
        ),
        (Some("points"), true)
    );
    assert_eq!(r["feature"]["points"], json!(["p1", "p5"]));
    let e = crate::server::handle(&mut s, crate::proto::Request::from_rpc("feature.add",
        Some(json!({"part": "pack", "type": "instance_pattern", "id": "x", "instances": ["pin-0"],
                    "form": "feature", "on": "lid/row"}))).unwrap()).unwrap_err();
    assert_eq!(e.code, crate::error::Code::InvalidParam);
    // The rebuild report names each following pattern's driver.
    let rep = must(&mut s, "rebuild", json!({"part": "pack"}));
    let bolts = rep["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "bolts")
        .unwrap();
    assert_eq!(
        (&bolts["form"], &bolts["driver"]),
        (&json!("points"), &json!("lid/layout"))
    );
}

/// `part.create` and `part.delete` in a capture session write nothing to
/// the folder (plan 31.B): a batch runs them captured.
#[test]
fn part_create_and_delete_run_captured() {
    let (dir, s) = with_part();
    let mut c = s.capturing(s.snapshot()).unwrap();
    let run = |c: &mut Session, m: &str, p: Value| {
        dispatch(c, None, None, Request::from_rpc(m, Some(p)).unwrap()).unwrap()
    };
    run(&mut c, "part.delete", json!({"part": "p"}));
    run(&mut c, "part.create", json!({"part": "q"}));
    assert!(
        dir.path().join("parts/p/part.json").is_file(),
        "the folder keeps p"
    );
    assert!(!dir.path().join("parts/q").exists());
    let w = c.captured();
    assert_eq!(w["parts/p/part.json"], None);
    assert!(w["parts/q/part.json"].is_some());
    assert!(c.captures() && !s.captures());
    let names: Vec<&str> = c.project().parts.keys().map(|i| i.as_str()).collect();
    assert_eq!(names, ["q"]);
}

/// What `feature::built` makes is what `feature.add` writes (plan 31.C).
#[test]
fn feature_adds_build_is_what_it_writes() {
    let (_dir, mut s) = crate::annotation::propose::tests::twin();
    let rig = crate::part::part_id("rig").unwrap();
    let pin = crate::part::part_id("pin").unwrap();
    for (pid, v) in [
        (
            &pin,
            json!({"part": "pin", "type": "box", "id": "b", "params": {"x": 3, "y": "4 mm", "z": 1}}),
        ),
        (
            &pin,
            json!({"part": "pin", "type": "cylinder", "id": "c", "params": {"radius": 1, "height": 2},
                   "placement": {"origin": [1, 2, 3]}}),
        ),
        (
            &pin,
            json!({"part": "pin", "type": "sketch", "id": "k", "plane": "yz"}),
        ),
        (
            &rig,
            json!({"part": "rig", "type": "instance", "id": "p2", "of": "pin",
                   "placement": {"origin": [0, 20, 0]}}),
        ),
    ] {
        let Request::FeatureAdd {
            ty,
            params,
            placement,
            fields,
            id,
            ..
        } = Request::from_rpc("feature.add", Some(v.clone())).unwrap()
        else {
            unreachable!()
        };
        let list = crate::part::order(s.project().part(pid).unwrap()).unwrap();
        let at = list.len();
        let given = crate::feature::Given {
            params,
            placement,
            fields,
        };
        let (f, _) =
            super::feature::built(&mut s, pid, &ty, given, id.as_deref(), &list, at).unwrap();
        call(&mut s, "feature.add", v).unwrap();
        let fid = crate::part::feature_id(id.as_deref().unwrap()).unwrap();
        let written = s.project().part(pid).unwrap().features[&fid]
            .as_ref()
            .unwrap()
            .to_json();
        assert_eq!(f.to_json(), written, "{ty}");
    }
}

/// A watched request marks what it changed and answers; the daemon's
/// watcher (here `flush`) tells subscribers, once for many writes
/// (#849). With nobody watching, nothing is marked.
#[test]
fn a_watched_write_is_published_by_the_watcher_not_the_request() {
    let (dir, s) = with_part();
    let mut live = Live::new();
    let mut slot = Some(s);
    settle(&mut slot, &mut live, dir.path());
    let mut s = slot.take().unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "param.set",
        json!({"part": "p", "parameters": {"width": "21 mm"}}),
    )
    .unwrap();
    assert!(live.coalesce.pending().is_none(), "nobody watches");
    let sub = live.hub.subscribe("p-x", &[Topic::Model]);
    let mark = |live: &mut Live| live.hub.send(Topic::Model, "marker", &json!({}));
    for w in ["22 mm", "23 mm", "24 mm"] {
        call_live(
            &mut s,
            &mut live,
            None,
            "param.set",
            json!({"part": "p", "parameters": {"width": w}}),
        )
        .unwrap();
    }
    mark(&mut live);
    assert!(drain(&sub).is_empty(), "the requests published nothing");
    assert!(live.coalesce.pending().is_some());
    crate::server::flush(&mut live, &mut s);
    mark(&mut live);
    let got = drain(&sub);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, "model.changed");
    assert!(live.coalesce.pending().is_none());
    // A read marks nothing.
    call_live(&mut s, &mut live, None, "part.list", json!({})).unwrap();
    assert!(live.coalesce.pending().is_none());
}

/// A window's own write is told before it is answered; an agent's, even
/// one subscribed under the same name (`ryucad watch` and a script are
/// both `agent`), waits for the watcher (#849).
#[test]
fn only_a_windows_own_write_is_told_on_its_path() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    let mut live = Live::new();
    let a = live.hello(live::Kind::Agent, Some("agent"), None).unwrap();
    let watch = live.hub.subscribe(&a, &[Topic::Model]);
    crate::server::publish(&mut live, &mut s);
    drained(&watch);
    let add =
        |id: &str| json!({"part": "p", "type": "sphere", "id": id, "params": {"radius": "5 mm"}});
    call_live(&mut s, &mut live, Some(&a), "feature.add", add("s1")).unwrap();
    assert!(live.coalesce.pending().is_some(), "an agent's write waits");
    assert!(
        drained(&watch)
            .iter()
            .all(|v| v["method"] != "model.changed")
    );
    crate::server::flush(&mut live, &mut s);
    assert!(
        drained(&watch)
            .iter()
            .any(|v| v["method"] == "model.changed")
    );
    // A window: a human, subscribed, editing.
    let h = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let window = live.hub.subscribe(&h, &[Topic::Model]);
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "edit"}),
    )
    .unwrap();
    call_live(&mut s, &mut live, Some(&h), "feature.add", add("s2")).unwrap();
    assert!(
        live.coalesce.pending().is_none(),
        "a window's write is told"
    );
    assert!(
        drained(&window)
            .iter()
            .any(|v| v["method"] == "model.changed")
    );
}

/// 35.D: a measurement shown is the caller's for everyone to see, until
/// hidden; a preview keeps to closed forms; `onto: screen` reads the
/// caller's camera.
#[test]
fn a_measurement_is_shown_hidden_and_previewed() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sphere", "id": "s", "params": {"radius": 1},
        "placement": {"origin": [10, 0, 0]}}),
    )
    .unwrap();
    let mut live = Live::new();
    let me = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "agent"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let top = face_facing(&mut s, [0.0, 0.0, 1.0]);
    let r = call_live(
        &mut s,
        &mut live,
        Some(&me),
        "measure",
        json!({"picks": [top.clone(), "p/s"], "show": true}),
    )
    .unwrap();
    let list = call_live(&mut s, &mut live, None, "participant.list", json!({})).unwrap();
    let mine = list["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == me.as_str())
        .unwrap();
    assert_eq!(mine["measure"], r["spec"], "{list}");
    call_live(&mut s, &mut live, Some(&me), "measure.hide", json!({})).unwrap();
    let list = call_live(&mut s, &mut live, None, "participant.list", json!({})).unwrap();
    let mine = list["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == me.as_str())
        .unwrap();
    assert_eq!(mine["measure"], Value::Null);
    // A face against a ball would mesh: a preview says so.
    let e = call_live(
        &mut s,
        &mut live,
        Some(&me),
        "measure",
        json!({"picks": [top.clone(), "p/s"], "preview": true}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["reason"].as_str()),
        (Code::MeasureFailed, Some("preview")),
        "{e:?}"
    );
    // The screen: the caller's view direction, recorded.
    let camera = json!({"eye": [0, 0, "100 mm"], "target": [0, 0, 0], "up": [0, 1, 0],
                        "projection": {"perspective": {"fov_deg": 30}}});
    call_live(
        &mut s,
        &mut live,
        Some(&me),
        "camera.set",
        json!({"camera": camera}),
    )
    .unwrap();
    let r = call_live(
        &mut s,
        &mut live,
        Some(&me),
        "measure",
        json!({"picks": [{"point": [0, 0, 0]}, {"point": ["3 mm", "4 mm", "12 mm"]}],
        "mode": "projected", "onto": "screen"}),
    )
    .unwrap();
    assert_eq!(
        r["spec"]["onto"],
        json!({"direction": [0.0, 0.0, -1.0], "from": "screen"})
    );
    assert_eq!(r["distance"]["value"], "12 mm");
    // With no session there is nobody to show it to.
    assert_eq!(
        call(&mut s, "measure", json!({"picks": [top], "show": true}))
            .unwrap_err()
            .code,
        Code::NoLiveSession
    );
}

/// 35.E: a measurement shown is saved by name; saved ones are listed and
/// deleted (a viewer can't save: `a_viewer_cant_save_a_measurement`).
#[test]
fn a_shown_measurement_is_saved_listed_and_deleted() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
    )
    .unwrap();
    let mut live = Live::new();
    let me = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "agent"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let top = face_facing(&mut s, [0.0, 0.0, 1.0]);
    call_live(
        &mut s,
        &mut live,
        Some(&me),
        "measure",
        json!({"picks": [top, {"point": [0, 0, 0]}], "show": true}),
    )
    .unwrap();
    let r = call_live(
        &mut s,
        &mut live,
        Some(&me),
        "measure.save",
        json!({"name": "Top", "range": {"max": "4 mm"}}),
    )
    .unwrap();
    assert_eq!(
        (
            r["measure"]["name"].as_str(),
            r["measure"]["status"].as_str()
        ),
        (Some("Top"), Some("pass")),
        "{r}"
    );
    let id = r["measure"]["id"].as_str().unwrap().to_owned();
    let l = call_live(&mut s, &mut live, Some(&me), "measure.list", json!({})).unwrap();
    assert_eq!(l["measures"].as_array().unwrap().len(), 1);
    // The write is logged: one undo takes it back.
    call_live(&mut s, &mut live, Some(&me), "undo", json!({})).unwrap();
    assert!(
        call(&mut s, "measure.list", json!({})).unwrap()["measures"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    call_live(&mut s, &mut live, Some(&me), "redo", json!({})).unwrap();
    call_live(
        &mut s,
        &mut live,
        Some(&me),
        "measure.delete",
        json!({"id": id}),
    )
    .unwrap();
    let e = call(&mut s, "measure.get", json!({"id": id})).unwrap_err();
    assert_eq!(e.code, Code::MeasureNotFound);
    // Nothing shown, no spec: refused.
    let e = call(&mut s, "measure.save", json!({})).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
}

/// #1312's review: a person in View can't save a measurement; in
/// Annotate they can, as they annotate.
#[test]
fn a_viewer_cant_save_a_measurement() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
    )
    .unwrap();
    let top = face_facing(&mut s, [0.0, 0.0, 1.0]);
    let mut live = Live::new();
    let h = live.hello(live::Kind::Human, Some("Dana"), None).unwrap();
    let save = json!({"spec": {"picks": [top, {"point": [0, 0, 0]}]}, "name": "Top"});
    let e = call_live(&mut s, &mut live, Some(&h), "measure.save", save.clone()).unwrap_err();
    assert_eq!(
        (e.code, e.details["needs"].clone()),
        (Code::ParticipantMode, json!(["annotate", "edit"]))
    );
    assert!(!s.root().join("measures").exists());
    call_live(
        &mut s,
        &mut live,
        Some(&h),
        "participant.mode",
        json!({"mode": "annotate"}),
    )
    .unwrap();
    call_live(&mut s, &mut live, Some(&h), "measure.save", save).unwrap();
}

/// 35.E: a saved measurement whose result changes after a write reaches
/// whoever watches `measures`; nobody watching, nothing is worked out.
#[test]
fn a_saved_measurement_that_starts_failing_is_announced() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
    )
    .unwrap();
    let top = face_facing(&mut s, [0.0, 0.0, 1.0]);
    let mut live = Live::new();
    // Nobody watching: nothing is kept.
    crate::server::publish(&mut live, &mut s);
    assert!(live.seen.measures.is_none());
    let sub = live.hub.subscribe("p-x", &[Topic::Measures]);
    call_live(
        &mut s,
        &mut live,
        None,
        "measure.save",
        json!({"spec": {"picks": [top, {"point": [0, 0, 0]}]}, "range": {"max": "4 mm"}}),
    )
    .unwrap();
    crate::server::publish(&mut live, &mut s);
    assert!(live.seen.measures.is_some());
    drained(&sub);
    call_live(
        &mut s,
        &mut live,
        None,
        "feature.edit",
        json!({"part": "p", "id": "b", "params": {"z": 5}}),
    )
    .unwrap();
    crate::server::flush(&mut live, &mut s);
    let notes = drained(&sub);
    let n = notes
        .iter()
        .find(|v| v["method"] == "measure.changed")
        .expect("told");
    assert_eq!(n["params"]["measures"][0]["status"], "fail", "{n}");
}

/// 35.F: a write's `assume` makes its marks in the same logged change, so
/// one undo takes both; each write pins what it touched; what pins
/// nothing refuses it before anything is written; a failing write makes
/// no mark.
#[test]
fn a_writes_assumptions_are_marks_in_the_same_change() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
    )
    .unwrap();
    let file = s.root().join("parts/p/features/b.json");
    let before = fs::read(&file).unwrap();
    let mut live = Live::new();
    let me = call_live(
        &mut s,
        &mut live,
        None,
        "session.hello",
        json!({"kind": "agent"}),
    )
    .unwrap()["participant"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = call_live(
        &mut s,
        &mut live,
        Some(&me),
        "feature.edit",
        json!({"part": "p", "id": "b", "params": {"x": 2},
               "assume": [{"comment": "2 mm is a guess", "confirm": "the supplier's drawing",
                           "field": "/params/x"}]}),
    )
    .unwrap();
    let id = r["assumed"][0].as_str().unwrap().to_owned();
    let marks = call(&mut s, "annotation.list", json!({"type": "assumption"})).unwrap();
    let m = &marks["annotations"][0];
    assert_eq!(m["id"], id.as_str());
    assert_eq!(m["pins"], json!([{"feature": "p/b", "field": "/params/x"}]));
    assert_eq!(
        (m["outdated"].clone(), m["confirm"].clone()),
        (json!(false), json!("the supplier's drawing"))
    );
    // One undo takes the edit and its mark.
    call_live(&mut s, &mut live, Some(&me), "undo", json!({})).unwrap();
    assert_eq!(fs::read(&file).unwrap(), before);
    let all = call(&mut s, "annotation.list", json!({})).unwrap();
    assert!(all["annotations"].as_array().unwrap().is_empty(), "{all}");
    // A feature added without an ID, and parameters: each pins its own.
    let r = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "params": {"radius": 1, "height": 2},
               "assume": [{"comment": "a 1 mm pin", "confirm": "the fixture's drawing",
                           "field": "/params/radius"}]}),
    )
    .unwrap();
    let fid = r["feature"]["id"].as_str().unwrap().to_owned();
    call(
        &mut s,
        "param.set",
        json!({"part": "p", "parameters": {"gap": "1 mm", "lip": "2 mm"},
               "assume": [{"comment": "both guessed", "confirm": "ask the molder"}]}),
    )
    .unwrap();
    let list = call(&mut s, "annotation.list", json!({"type": "assumption"})).unwrap();
    let pins: Vec<Value> = list["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["pins"].clone())
        .collect();
    assert!(
        pins.contains(&json!([{"feature": format!("p/{fid}"), "field": "/params/radius"}])),
        "{pins:?}"
    );
    assert!(
        pins.contains(&json!([{"param": "gap", "part": "p"}, {"param": "lip", "part": "p"}])),
        "{pins:?}"
    );
    // Refused before anything is written.
    for (m, p) in [
        (
            "part.create",
            json!({"part": "q", "assume": [{"comment": "a", "confirm": "b"}]}),
        ),
        (
            "feature.edit",
            json!({"part": "p", "id": "b", "dry_run": true, "params": {"x": 3},
                   "assume": [{"comment": "a", "confirm": "b"}]}),
        ),
        (
            "param.set",
            json!({"part": "p", "parameters": {"w": "2 mm"},
                   "assume": [{"comment": "a", "confirm": "b", "field": "/x"}]}),
        ),
        (
            "feature.edit",
            json!({"part": "p", "id": "b", "params": {"x": 3},
                   "assume": [{"comment": "a", "confirm": " "}]}),
        ),
    ] {
        let e = call(&mut s, m, p.clone()).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{m} {p}");
    }
    assert!(!s.root().join("parts/q").exists());
    // A write that fails makes no mark.
    let n = list["annotations"].as_array().unwrap().len();
    call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "nothing", "params": {"x": 2},
               "assume": [{"comment": "a", "confirm": "b"}]}),
    )
    .unwrap_err();
    let after = call(&mut s, "annotation.list", json!({})).unwrap();
    assert_eq!(after["annotations"].as_array().unwrap().len(), n);
}

/// 35.F: a batch carries `assume` per op, its marks written in the
/// batch's one pass; a proposal refuses it (a change that isn't written
/// can't be marked, and a proposal never writes an annotation).
#[test]
fn a_batch_marks_per_op_and_a_proposal_refuses_assume() {
    let (_dir, mut s) = with_part();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
    )
    .unwrap();
    let r = call(
        &mut s,
        "batch",
        json!({"ops": [
            {"method": "param.set", "params": {"part": "p", "parameters": {"w": "3 mm"},
              "assume": [{"comment": "w guessed", "confirm": "ask"}]}},
            {"method": "feature.edit", "params": {"part": "p", "id": "b", "params": {"x": 2},
              "assume": [{"comment": "x guessed", "confirm": "measure", "field": "/params/x"}]}}]}),
    )
    .unwrap();
    assert_eq!(
        r["ops"][0]["result"]["assumed"].as_array().unwrap().len(),
        1,
        "{r}"
    );
    let marks = call(&mut s, "annotation.list", json!({"type": "assumption"})).unwrap();
    assert_eq!(marks["annotations"].as_array().unwrap().len(), 2);
    let e = call(
        &mut s,
        "annotation.propose",
        json!({"request": {"method": "feature.edit",
                           "params": {"part": "p", "id": "b", "params": {"x": 4},
                                      "assume": [{"comment": "a", "confirm": "b"}]}}}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["pointer"].as_str()),
        (Code::InvalidParam, Some("/request/params/assume"))
    );
}

/// #816: a cut that changes nothing (inside a bore) is a warning in
/// feature.add's and feature.edit's answers and under its feature in the
/// rebuild, and the join after it builds.
#[test]
fn a_cut_that_changes_nothing_warns_and_the_part_builds_on() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "demo"})).unwrap();
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("demo");
        call(s, "feature.add", f).unwrap()
    };
    let cylinder = |id: &str, op: &str, r: f64, h: f64, at: [f64; 3]| {
        json!({"type": "cylinder", "id": id, "operation": op, "targets": ["base"],
               "params": {"radius": r, "height": h}, "placement": {"origin": at}})
    };
    add(
        &mut s,
        json!({"type": "cylinder", "id": "base", "params": {"radius": 20, "height": 10}}),
    );
    add(&mut s, cylinder("bore", "cut", 6.0, 14.0, [0.0, 0.0, -2.0]));
    // Said on purpose (#1944): refused without allow_no_effect.
    let mut redundant = cylinder("redundant", "cut", 5.0, 14.0, [0.0, 0.0, -2.0]);
    redundant["allow_no_effect"] = json!(true);
    let v = add(&mut s, redundant);
    let w = &v["warnings"][0];
    assert_eq!(
        (&w["code"], &w["feature"], &w["target"], &w["tool"]),
        (
            &json!("feature_no_effect"),
            &json!("redundant"),
            &json!("base"),
            &json!("redundant")
        ),
        "{v}"
    );
    let v = add(&mut s, cylinder("boss", "join", 4.0, 6.0, [12.0, 0.0, 8.0]));
    assert!(v.get("warnings").is_none(), "{v}");
    let rb = call(&mut s, "rebuild", json!({"part": "demo"})).unwrap();
    assert_eq!(rb["parts"][0]["failed"], 0, "{rb}");
    let features = rb["parts"][0]["features"].as_array().unwrap();
    let redundant = features.iter().find(|f| f["id"] == "redundant").unwrap();
    assert_eq!(redundant["ok"], true, "{redundant}");
    assert_eq!(
        redundant["warnings"][0]["code"], "feature_no_effect",
        "{redundant}"
    );
    // An edit that makes it cut, clear of the boss, takes the warning away.
    let v = call(
        &mut s,
        "feature.edit",
        json!({"part": "demo", "id": "redundant", "params": {"radius": 7}}),
    )
    .unwrap();
    assert!(v.get("warnings").is_none(), "{v}");
}

/// #1661: an assembly placing a part of nested inserts (`c` inserts `b`,
/// which inserts the box `a`) names its occurrence by the instance path
/// alone, and the occurrence's solid by its key, `<insert>/<source key>`
/// at every level: `inspect` and `mesh.get` agree, and the insert's own
/// path inside the part (`c1/ib/ia`, what 0.12's window asked for) is no
/// occurrence.
#[test]
fn nested_inserts_occurrences_are_named_by_instance_path() {
    let (_dir, mut s) = fresh();
    let mut must =
        |m: &str, p: Value| call(&mut s, m, p.clone()).unwrap_or_else(|e| panic!("{m} {p}: {e:?}"));
    must("part.create", json!({"part": "a"}));
    must(
        "feature.add",
        json!({"part": "a", "type": "box", "id": "blk",
               "params": {"x": "10 mm", "y": "10 mm", "z": "10 mm"}}),
    );
    for (part, id, of) in [("b", "ia", "a"), ("c", "ib", "b")] {
        must("part.create", json!({"part": part}));
        must(
            "feature.add",
            json!({"part": part, "type": "insert", "id": id, "of": of, "rev": "working",
                   "placement": {"origin": ["0 mm", "0 mm", "5 mm"]}}),
        );
    }
    must("part.create", json!({"part": "d", "kind": "assembly"}));
    must(
        "feature.add",
        json!({"part": "d", "type": "instance", "id": "c1", "of": "c"}),
    );
    let d = must("inspect", json!({"part": "d"}));
    let (o, c) = (&d["occurrences"][0], &d["parts"][0]);
    assert_eq!(
        (o["path"].as_str(), c["bodies"][0]["solid"].as_str()),
        (Some("c1"), Some("ib/ia/blk")),
        "{d}"
    );
    let v = must("mesh.get", json!({"part": "d", "features": ["c1"]}));
    let labels: Vec<&str> = v["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["feature"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["c1/ib/ia/blk"], "{v}");
    let e = call(
        &mut s,
        "mesh.get",
        json!({"part": "d", "features": ["c1/ib/ia"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::NotFound);
}

#[test]
fn renders_draw_coordinate_systems_as_triads_unless_told_not_to() {
    use crate::render::{AXIS_Z, NOTE};
    let (dir, mut s, _) = with_datums();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "coordinate_system", "id": "cs", "by": "offset",
               "from": "world", "translate": ["10 mm", "5 mm", "5 mm"]}),
    )
    .unwrap();
    drop(s);
    let count = |params: Value, c: crate::render::Rgb| {
        let px = c.map(|x| (x * 255.0 + 0.5) as u8);
        let s = Session::open(dir.path()).unwrap();
        render_pixels(dir.path(), s, params)
            .into_iter()
            .filter(|p| *p == px)
            .count()
    };
    let base = json!({"part": "p", "view": "front", "width": 160, "height": 120});
    let mut off = base.clone();
    off["datums"] = json!(false);
    // Its z in the origin's blue, more of it than with datums off.
    assert!(count(base.clone(), AXIS_Z) > count(off, AXIS_Z) + 5);
    let mut lit = base;
    lit["highlight"] = json!(["p/cs"]);
    assert!(count(lit, NOTE) > 5);
}

#[test]
fn a_coordinate_system_is_inspected_and_measured_as_itself() {
    let (_dir, mut s, top) = with_datums();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "coordinate_system", "id": "cs", "by": "offset",
               "from": "world", "translate": ["0 mm", "0 mm", "2 mm"]}),
    )
    .unwrap();
    // Inspect gives its frame; the model lists it with the datums.
    let v = call(&mut s, "inspect", json!({"part": "p", "feature": "cs"})).unwrap();
    let d = &v["datum"]["datum"];
    assert_eq!(d["kind"], "coordinate_system", "{v}");
    assert_eq!(d["origin_m"], json!([0.0, 0.0, 0.002]));
    assert_eq!(d["y"], json!([0.0, 1.0, 0.0]));
    let v = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    assert_eq!(v["datums"].as_array().unwrap().len(), 4, "{v}");
    // Alone it is its frame; with the top face, its origin.
    let m = call(&mut s, "measure", json!({"entities": ["p/cs"]})).unwrap();
    assert_eq!(m["kind"], "coordinate system", "{m}");
    assert_eq!(m["z"], json!([0.0, 0.0, 1.0]));
    assert_eq!(m["origin"]["m"], json!([0.0, 0.0, 0.002]));
    let m = call(&mut s, "measure", json!({"entities": ["p/cs", top]})).unwrap();
    assert_eq!(m["distance"]["m"], 0.003, "{m}");
    assert_eq!(m["kinds"][0], "coordinate system");
    // Hidden and highlighted as a datum is.
    assert_eq!(crate::visibility::reach(&mut s, "p/cs").unwrap(), ["p/cs"]);
    let r = crate::entity::EntityRef::parse("p/cs").unwrap();
    assert_eq!(
        r.resolve(&mut s).unwrap(),
        crate::entity::Target::Datum("coordinate_system")
    );
}

/// ryucad 46.D: a bought part placed in one call, placed again by its
/// part, each place one undo, and refused into a part.
#[test]
fn a_component_is_placed_in_one_call_and_placed_again_by_its_part() {
    let (dir, mut s) = fresh();
    let mut live = Live::new();
    fs::write(
        dir.path().join("components.json"),
        crate::doc::canonical::to_string(&json!({"format": 1, "kind": "ryucad.components",
            "series": {"EDLA": {"family": "socket_head_screw", "supplier": "JLCMC",
                "sizes": {"M3": {"head_diameter": "5.5 mm", "head_height": "3 mm",
                                 "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}})),
    )
    .unwrap();
    call_live(
        &mut s,
        &mut live,
        None,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    let place = json!({"source": "EDLA-S1-M3-L8", "into": "frame", "series": "EDLA",
                       "size": "M3", "dimensions": {"length": "8 mm"},
                       "placement": {"origin": [10, 0, 0]}});
    // A dry run writes nothing, and says where each number came from.
    let mut dry = place.clone();
    dry["dry_run"] = json!(true);
    let d = call_live(&mut s, &mut live, None, "components.place", dry).unwrap();
    assert_eq!(d["part"], "edla-s1-m3-l8");
    assert_eq!(d["created"], true);
    assert_eq!(d["sources"]["length"], "given");
    assert_eq!(d["sources"]["head_height"], "components.json");
    assert!(!dir.path().join("parts/edla-s1-m3-l8").exists());
    let v = call_live(&mut s, &mut live, None, "components.place", place.clone()).unwrap();
    assert_eq!(v["part"], "edla-s1-m3-l8");
    assert_eq!(v["created"], true);
    let props = call(&mut s, "props.get", json!({"part": "edla-s1-m3-l8"})).unwrap();
    let text = props.to_string();
    assert!(text.contains("\"buy\""), "{props}");
    assert!(text.contains("Socket head screw M3 x 8 mm"), "{props}");
    // Placed again: the same part, a second instance.
    let w = call_live(&mut s, &mut live, None, "components.place", place).unwrap();
    assert_eq!(w["created"], false);
    let frame = Id::parse("frame", "part").unwrap();
    assert_eq!(s.rebuilt(&frame).unwrap().failed(), 0);
    assert_eq!(s.project().part(&frame).unwrap().order().len(), 2);
    // Each place is one undo: the second undone leaves one instance and
    // the part; the first undone leaves neither.
    call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
    assert_eq!(s.project().part(&frame).unwrap().order().len(), 1);
    assert!(dir.path().join("parts/edla-s1-m3-l8").exists());
    call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
    assert_eq!(s.project().part(&frame).unwrap().order().len(), 0);
    assert!(!dir.path().join("parts/edla-s1-m3-l8").exists());
    // Into a part: refused, with the hint to insert it.
    call(&mut s, "part.create", json!({"part": "plate"})).unwrap();
    let e = call(
        &mut s,
        "components.place",
        json!({"source": "EDLA-S1-M3-L8", "into": "plate", "series": "EDLA", "size": "M3",
               "dimensions": {"length": "8 mm"}}),
    )
    .unwrap_err();
    assert_eq!(e.details["reason"], "not_an_assembly");
    assert!(e.details["hint"].as_str().unwrap().contains("insert"));
    // A part of that ID that isn't a component: refused.
    call(&mut s, "part.create", json!({"part": "edla-s1-m3-l8"})).unwrap();
    let e = call(
        &mut s,
        "components.place",
        json!({"source": "EDLA-S1-M3-L8", "into": "frame", "series": "EDLA", "size": "M3",
               "dimensions": {"length": "8 mm"}}),
    )
    .unwrap_err();
    assert_eq!(e.details["reason"], "part_taken");
    // A place whose instance is refused writes nothing, the new part
    // included: an instance ID taken, or a stale revision.
    let ok = json!({"source": "EDLA-S1-M3-L10", "into": "frame", "series": "EDLA",
                    "size": "M3", "dimensions": {"length": "10 mm"}, "part": "l10"});
    let mut first = ok.clone();
    first["part"] = json!("l10-first");
    first["id"] = json!("s1");
    first["source"] = json!("EDLA-S1-M3-L12");
    call_live(&mut s, &mut live, None, "components.place", first).unwrap();
    let files = crate::activity::snapshot(dir.path()).unwrap();
    let undos = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
    for bad in [json!({"id": "s1"}), json!({"expected_revision": "0123"})] {
        let mut p = ok.clone();
        for (k, v) in bad.as_object().unwrap() {
            p[k] = v.clone();
        }
        call_live(&mut s, &mut live, None, "components.place", p).unwrap_err();
        assert!(!dir.path().join("parts/l10").exists(), "{bad}");
        assert_eq!(
            crate::activity::snapshot(dir.path()).unwrap(),
            files,
            "{bad}"
        );
        assert!(
            !s.project()
                .parts
                .contains_key(&Id::parse("l10", "part").unwrap())
        );
        let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
        assert_eq!(log, undos, "{bad}: nothing logged");
    }
    call_live(&mut s, &mut live, None, "components.place", ok).unwrap();
    assert!(dir.path().join("parts/l10").exists());
}

/// ryucad 46.E: components.sync, through the daemon's request and inline.
#[test]
fn components_sync_fills_the_machines_cache_never_the_project() {
    let (_d, mut s) = fresh();
    let cache = tempfile::tempdir().unwrap();
    s.set_components_root(cache.path().join("components"));
    let base = crate::testing::serve_site(crate::components::jlcmc::fixture_site());
    let before = std::fs::read_dir(s.root()).unwrap().count();
    let v = call(
        &mut s,
        "components.sync",
        json!({"series": ["HGYG"], "from": base}),
    )
    .unwrap();
    assert_eq!(v["synced"][0]["series"], "HGYG");
    assert!(cache.path().join("components/jlcmc/HGYG.json").is_file());
    assert_eq!(
        std::fs::read_dir(s.root()).unwrap().count(),
        before,
        "nothing in the project"
    );
    // A sync is long work, done without the daemon's lock.
    assert!(crate::daemon::LONG.contains(&"components.sync"));
    let req: crate::proto::Request =
        serde_json::from_value(json!({"method": "components.sync", "params": {"from": base}}))
            .unwrap();
    let mut slot = Some(s);
    let work = crate::server::prepare_job(&mut slot, &req, &ryu_session::job::Job::default())
        .expect("prepared");
    let apply = work();
    let mut s = slot.take().unwrap();
    apply(&mut s);
    assert!(s.synced_mut().is_some());
    // The request takes what was fetched, and fetches nothing under the lock.
    let v = call(&mut s, "components.sync", json!({"from": base})).unwrap();
    // EDLA, EMLA, EPDA, HGYG and TPAA: the fixture site's decoded series,
    // its nut and washer pages among them (ryucad 50.B).
    assert_eq!(v["synced"].as_array().unwrap().len(), 5);
    assert!(s.synced_mut().is_none());
    let e = call(
        &mut s,
        "components.sync",
        json!({"series": ["NOPE"], "from": base}),
    )
    .unwrap_err();
    assert_eq!(e.details["reason"], "unknown_series");
}

/// ryucad 46.E: a part number placed with no flags records its catalogue,
/// with when the cache fetched it and the series' page.
#[test]
fn a_decoded_part_number_is_placed_and_records_its_catalogue() {
    let (_d, mut s) = fresh();
    let cache = tempfile::tempdir().unwrap();
    s.set_components_root(cache.path().join("components"));
    std::fs::write(
        s.root().join("components.json"),
        r#"{"format":1,"kind":"ryucad.components","series":{"HGYG":{"family":"rubber_mount","sizes":{"2015-M6":{"bore_depth":"6 mm"}}}}}"#,
    )
    .unwrap();
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    s.reload().unwrap();
    // Not synced: it places all the same, with no fetched_at.
    let v = call(
        &mut s,
        "components.place",
        json!({"source": "HGYG-Z-2015-M6-L18", "into": "frame", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(
        v["feature"]["catalogue"],
        json!({"source": "jlcmc", "series": "HGYG"})
    );
    assert_eq!(v["sources"]["stud_length"], "part_number");
    assert_eq!(v["sources"]["bore_depth"], "components.json");
    let base = crate::testing::serve_site(crate::components::jlcmc::fixture_site());
    call(
        &mut s,
        "components.sync",
        json!({"series": ["HGYG"], "from": base}),
    )
    .unwrap();
    let v = call(
        &mut s,
        "components.place",
        json!({"source": "HGYG-Z-2015-M6-L18", "into": "frame"}),
    )
    .unwrap();
    assert_eq!(v["part"], "hgyg-z-2015-m6-l18");
    let f = call(
        &mut s,
        "feature.show",
        json!({"part": "hgyg-z-2015-m6-l18", "id": "component"}),
    )
    .unwrap();
    assert_eq!(f["catalogue"]["source"], "jlcmc");
    // The sync's own time, written as RFC 3339.
    assert!(
        f["catalogue"]["fetched_at"]
            .as_str()
            .unwrap()
            .ends_with('Z'),
        "{f}"
    );
    assert!(
        f["supplier"]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://jlcmc.com/product/s/H04/HGYG/"),
        "{f}"
    );
    assert_eq!(f["ends"], json!(["stud", "bore"]));
    assert!(v.get("warnings").is_none(), "{v}");
    // A cache that can't be read still places, and says so.
    std::fs::write(cache.path().join("components/jlcmc/HGYG.json"), "{not json").unwrap();
    let v = call(
        &mut s,
        "components.place",
        json!({"source": "HGYG-Z-2015-M6-L18", "into": "frame", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(v["warnings"][0]["code"], "invalid_json", "{v}");
    assert!(
        v["warnings"][0]["details"]["path"]
            .as_str()
            .unwrap()
            .ends_with("HGYG.json"),
        "{v}"
    );
    assert!(v["feature"]["catalogue"].get("fetched_at").is_none());
}

/// A frame with two HGYG mounts (one part) and an EDLA screw placed from
/// a fake JLCMC site's cache, `components.json` giving their dimensions:
/// the session, and the cache folder it reads.
fn priced_frame() -> (tempfile::TempDir, Session, tempfile::TempDir) {
    let (d, mut s) = fresh();
    let cache = tempfile::tempdir().unwrap();
    s.set_components_root(cache.path().join("components"));
    std::fs::write(
        s.root().join("components.json"),
        r#"{"format":1,"kind":"ryucad.components","series":{
            "EDLA":{"family":"socket_head_screw","sizes":{"M3":{"head_diameter":"5.5 mm","head_height":"3 mm","socket_across_flats":"2.5 mm","socket_depth":"1.3 mm"}}},
            "HGYG":{"family":"rubber_mount","sizes":{"2015-M6":{"bore_depth":"6 mm"}}}}}"#,
    )
    .unwrap();
    s.reload().unwrap();
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    let base = crate::testing::serve_site(crate::components::jlcmc::fixture_site());
    call(&mut s, "components.sync", json!({"from": base})).unwrap();
    for (mpn, id) in [
        ("HGYG-Z-2015-M6-L18", "m1"),
        ("HGYG-Z-2015-M6-L18", "m2"),
        ("EDLA-S1-M3-L8", "s1"),
    ] {
        call(
            &mut s,
            "components.place",
            json!({"source": mpn, "into": "frame", "id": id}),
        )
        .unwrap();
    }
    (d, s, cache)
}

/// ryucad 50.D: the JLCMC sheet lists each JLCMC part number once with its
/// total, in JLCMC's template's columns; a line not in `each` is left out
/// and named; no JLCMC line, no sheet.
#[test]
fn the_jlcmc_sheet_sums_each_mpn() {
    use ryupdm::bom::xlsx::Cell;
    let (_d, mut s, _c) = priced_frame();
    let rows = crate::bom::flat_of(&mut s, "frame");
    let (sheet, skipped) = crate::components::jlcmc::bom_sheet(&rows);
    let sheet = sheet.unwrap();
    assert!(skipped.is_empty());
    assert_eq!(sheet.name, "JLCMC");
    assert_eq!(sheet.header, crate::components::jlcmc::BOM_COLUMNS);
    assert_eq!(
        sheet.header,
        [
            "*Customer Part #",
            "JLCMC Part #",
            "*Product Description",
            "*Quantity",
            "Remark"
        ]
    );
    let line = |mpn: &str| {
        sheet
            .lines
            .iter()
            .find(|l| l.cells[1] == Cell::Text(mpn.into()))
            .unwrap_or_else(|| panic!("{mpn}: {:?}", sheet.lines))
            .clone()
    };
    let m = line("HGYG-Z-2015-M6-L18");
    assert_eq!(m.cells[0], Cell::Text("hgyg-z-2015-m6-l18".into()));
    assert_eq!(m.cells[3], Cell::Number("2".into()));
    assert_eq!(m.cells[4], Cell::Empty);
    assert!(matches!(m.cells[2], Cell::Text(_)));
    assert_eq!(line("EDLA-S1-M3-L8").cells[3], Cell::Number("1".into()));
    assert_eq!(sheet.lines.len(), 2);
    // A part number is the customer's number, where the part has one.
    call(
        &mut s,
        "props.set",
        json!({"part": "edla-s1-m3-l8", "properties": {"number": "SCR-8", "name": "Screw M3x8"}}),
    )
    .unwrap();
    let rows = crate::bom::flat_of(&mut s, "frame");
    let sheet = crate::components::jlcmc::bom_sheet(&rows).0.unwrap();
    let e = sheet
        .lines
        .iter()
        .find(|l| l.cells[1] == Cell::Text("EDLA-S1-M3-L8".into()))
        .unwrap();
    assert_eq!(e.cells[0], Cell::Text("SCR-8".into()));
    assert_eq!(e.cells[2], Cell::Text("Screw M3x8".into()));
    // Two parts of one JLCMC number are one line to order: both numbers,
    // and their total (#2009).
    let mut number = |n: &str| {
        let set = json!({"part": "edla-s1-m3-l8", "properties": {"number": n}});
        call(&mut s, "props.set", set).unwrap();
        crate::bom::flat_of(&mut s, "frame")
    };
    let mut two = number("SCR-8");
    let theirs = number("SCR-9");
    let screw = |f: &&ryupdm::bom::Flat| f.row.part.as_str() == "edla-s1-m3-l8";
    let mut other = theirs.iter().find(screw).unwrap().clone();
    other.row.part = Id::parse("other-screw", "part").unwrap();
    other.total = 5;
    two.push(other);
    let sheet = crate::components::jlcmc::bom_sheet(&two).0.unwrap();
    assert_eq!(sheet.lines.len(), 2, "{:?}", sheet.lines);
    let e = sheet
        .lines
        .iter()
        .find(|l| l.cells[1] == Cell::Text("EDLA-S1-M3-L8".into()))
        .unwrap();
    assert_eq!(e.cells[0], Cell::Text("SCR-8;SCR-9".into()));
    assert_eq!(e.cells[3], Cell::Number("6".into()));
    // Counted in metres: no count to order, so left out and named.
    call(
        &mut s,
        "props.set",
        json!({"part": "edla-s1-m3-l8", "properties": {"uom": "m", "amount": "8 mm"}}),
    )
    .unwrap();
    let rows = crate::bom::flat_of(&mut s, "frame");
    let (sheet, skipped) = crate::components::jlcmc::bom_sheet(&rows);
    assert_eq!(sheet.unwrap().lines.len(), 1);
    assert_eq!(skipped[0]["mpn"], "EDLA-S1-M3-L8", "{skipped:?}");
    // No JLCMC line, no sheet.
    let (none, _) = crate::components::jlcmc::bom_sheet(&[]);
    assert!(none.is_none());
}

/// A workbook's parts by name, as text.
fn book_parts(bytes: &[u8]) -> std::collections::BTreeMap<String, String> {
    ryupdm::package::zip::read(bytes, 1 << 24, &[])
        .unwrap()
        .into_iter()
        .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
        .collect()
}

/// ryucad 50.D: a priced workbook's prices are numbers in the price format,
/// the Flat sheet ends with a bold total per currency, and the JLCMC
/// sheet follows; unpriced, there are no price columns.
#[test]
fn a_priced_workbook_has_numeric_prices_and_totals() {
    let (_d, mut s, _c) = priced_frame();
    let ask = |prices: bool| crate::bom::Ask {
        part: Some("frame"),
        rev: None,
        flat: false,
        depth: None,
        format: Some("xlsx"),
        prices,
    };
    let (v, book) = crate::bom::read(&mut s, &ask(true)).unwrap();
    assert_eq!(v["prices"]["total"], json!({"USD": "0.6349"}));
    let parts = book_parts(&book.unwrap());
    let wb = &parts["xl/workbook.xml"];
    assert!(
        wb.contains("name=\"Indented\"")
            && wb.contains("name=\"Flat\"")
            && wb.contains("name=\"JLCMC\""),
        "{wb}"
    );
    let flat = &parts["xl/worksheets/sheet2.xml"];
    // HGYG at 2: unit 0.3122, extended 0.6244, price-formatted numbers.
    assert!(flat.contains("s=\"2\"><v>0.3122</v>"), "{flat}");
    assert!(flat.contains("s=\"2\"><v>0.6244</v>"), "{flat}");
    // The total: bold, `total` and USD as text, the sum a bold price.
    assert!(
        flat.contains("<t>total</t>") && flat.contains("<t>USD</t>"),
        "{flat}"
    );
    assert!(flat.contains("s=\"3\"><v>0.6349</v>"), "{flat}");
    let jlcmc = &parts["xl/worksheets/sheet3.xml"];
    assert!(
        jlcmc.contains("<t>JLCMC Part #</t>") && jlcmc.contains("<t>HGYG-Z-2015-M6-L18</t>"),
        "{jlcmc}"
    );
    // Unpriced: no price columns, no totals; JLCMC still there.
    let (v, book) = crate::bom::read(&mut s, &ask(false)).unwrap();
    assert!(v.get("prices").is_none());
    let parts = book_parts(&book.unwrap());
    let flat = &parts["xl/worksheets/sheet2.xml"];
    assert!(
        !flat.contains("unit_price") && !flat.contains("<t>total</t>"),
        "{flat}"
    );
    assert!(parts.contains_key("xl/worksheets/sheet3.xml"));
    // The same call, the same bytes.
    let a = crate::bom::read(&mut s, &ask(true)).unwrap().1;
    let b = crate::bom::read(&mut s, &ask(true)).unwrap().1;
    assert_eq!(a, b);
}

/// #2009: text longer than Excel takes in a cell is refused, naming the
/// sheet and the cell; the CSV has no such bound.
#[test]
fn a_workbook_refuses_text_past_a_cell() {
    let (_d, mut s, _c) = priced_frame();
    let mut named = |n: usize, format: &str| {
        let set = json!({"part": "edla-s1-m3-l8", "properties": {"name": "x".repeat(n)}});
        call(&mut s, "props.set", set).unwrap();
        call(
            &mut s,
            "bom.get",
            json!({"part": "frame", "format": format}),
        )
    };
    named(32_767, "xlsx").unwrap();
    named(32_768, "csv").unwrap();
    let e = named(32_768, "xlsx").unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
    assert_eq!(e.details["sheet"], "Indented", "{:?}", e.details);
    assert!(e.details["cell"].is_string());
    assert_eq!(e.details["length"], 32_768);
}

/// ryucad 50.D: `bom.get` with `format: xlsx` answers the workbook's bytes
/// as the request router gives them (the same as in process), or writes
/// them to `out` as `export` does; `flat` and a CSV `out` are refused, and
/// a project file is never written over.
#[test]
fn bom_xlsx_answers_its_bytes_or_writes_them_to_out() {
    let (_d, mut s, _c) = priced_frame();
    fn ask(s: &mut Session, p: Value) -> crate::error::Result<crate::proto::Answer> {
        answer_live(
            s,
            None,
            None,
            Request::from_rpc("bom.get", Some(p)).unwrap(),
        )
    }
    let a = ask(
        &mut s,
        json!({"part": "frame", "format": "xlsx", "prices": true}),
    )
    .unwrap();
    let bytes = a.binary.clone().unwrap();
    assert_eq!(a.result["prices"]["total"], json!({"USD": "0.6349"}));
    assert!(a.result.get("tree").is_none(), "{}", a.result);
    let (_, in_process) = crate::bom::read(
        &mut s,
        &crate::bom::Ask {
            part: Some("frame"),
            rev: None,
            flat: false,
            depth: None,
            format: Some("xlsx"),
            prices: true,
        },
    )
    .unwrap();
    assert_eq!(Some(bytes.clone()), in_process);
    // Written to out: the same bytes, said where and how many.
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bom.xlsx");
    let a = ask(
        &mut s,
        json!({"part": "frame", "format": "xlsx", "prices": true, "out": out}),
    )
    .unwrap();
    assert!(a.binary.is_none());
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    assert_eq!(a.result["bytes"], bytes.len());
    assert!(a.result["blake3"].is_string());
    // Twice, the same bytes.
    ask(
        &mut s,
        json!({"part": "frame", "format": "xlsx", "prices": true, "out": out}),
    )
    .unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    // Both views are always there: flat is refused.
    let e = ask(
        &mut s,
        json!({"part": "frame", "format": "xlsx", "flat": true}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["param"].as_str()),
        (Code::InvalidParam, Some("flat"))
    );
    // out is the workbook's only.
    let e = ask(
        &mut s,
        json!({"part": "frame", "format": "csv", "out": out}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["param"].as_str()),
        (Code::InvalidParam, Some("out"))
    );
    // Never over a project file.
    let part_json = s.root().join("parts/frame/part.json");
    let before = std::fs::read(&part_json).unwrap();
    let e = ask(
        &mut s,
        json!({"part": "frame", "format": "xlsx", "out": part_json}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::InvalidParam, "{e}");
    assert_eq!(std::fs::read(&part_json).unwrap(), before);
    // A depth limits the Indented sheet only.
    let mut book = |p: Value| ask(&mut s, p).unwrap().binary.unwrap();
    let whole = book(json!({"part": "frame", "format": "xlsx"}));
    let shallow = book(json!({"part": "frame", "format": "xlsx", "depth": 1}));
    assert_eq!(
        book_parts(&shallow)["xl/worksheets/sheet2.xml"],
        book_parts(&whole)["xl/worksheets/sheet2.xml"]
    );
}

/// ryucad 46.E: bom --prices prices component lines from the machine's
/// cache: each line at its count, the total from the flat BOM, the CSV's
/// five columns after supplier and mpn; a line with no price says why.
#[test]
fn bom_prices_come_from_the_cache_exactly() {
    let (_d, mut s) = fresh();
    let cache = tempfile::tempdir().unwrap();
    s.set_components_root(cache.path().join("components"));
    std::fs::write(
        s.root().join("components.json"),
        r#"{"format":1,"kind":"ryucad.components","series":{
            "EDLA":{"family":"socket_head_screw","sizes":{"M3":{"head_diameter":"5.5 mm","head_height":"3 mm","socket_across_flats":"2.5 mm","socket_depth":"1.3 mm"}}},
            "HGYG":{"family":"rubber_mount","sizes":{"2015-M6":{"bore_depth":"6 mm"}}}}}"#,
    )
    .unwrap();
    s.reload().unwrap();
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    let base = crate::testing::serve_site(crate::components::jlcmc::fixture_site());
    call(&mut s, "components.sync", json!({"from": base})).unwrap();
    for (mpn, id) in [
        ("HGYG-Z-2015-M6-L18", "m1"),
        ("HGYG-Z-2015-M6-L18", "m2"),
        ("EDLA-S1-M3-L8", "s1"),
    ] {
        call(
            &mut s,
            "components.place",
            json!({"source": mpn, "into": "frame", "id": id}),
        )
        .unwrap();
    }
    let plain = call(
        &mut s,
        "bom.get",
        json!({"part": "frame", "flat": true, "format": "csv"}),
    )
    .unwrap();
    assert!(plain.get("prices").is_none());
    let v = call(
        &mut s,
        "bom.get",
        json!({"part": "frame", "flat": true, "format": "csv", "prices": true}),
    )
    .unwrap();
    let row = |mpn: &str| {
        v["flat"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["mpn"] == mpn)
            .unwrap()
            .clone()
    };
    let m = row("HGYG-Z-2015-M6-L18");
    assert_eq!(
        (m["unit_price"].as_str(), m["extended"].as_str()),
        (Some("0.3122"), Some("0.6244"))
    );
    assert_eq!(
        (m["currency"].as_str(), m["price_break"].as_u64()),
        (Some("USD"), Some(1))
    );
    assert!(m["price_fetched_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(v["prices"]["total"], json!({"USD": "0.6349"}));
    assert_eq!(
        (
            v["prices"]["priced"].as_u64(),
            v["prices"]["missing"].as_u64()
        ),
        (Some(2), Some(0))
    );
    let csv = v["csv"].as_str().unwrap();
    assert!(
        csv.lines()
            .next()
            .unwrap()
            .ends_with(",supplier,mpn,unit_price,currency,price_break,extended,price_fetched_at"),
        "{csv}"
    );
    assert!(
        csv.contains(",JLCMC,HGYG-Z-2015-M6-L18,0.3122,USD,1,0.6244,"),
        "{csv}"
    );
    assert_eq!(
        v["columns"].as_array().unwrap().last().unwrap(),
        "price_fetched_at"
    );
    // The tree prices each line at its own count; the total is the flat one.
    let t = call(&mut s, "bom.get", json!({"part": "frame", "prices": true})).unwrap();
    let kids = t["tree"]["children"].as_array().unwrap();
    let mount = kids
        .iter()
        .find(|r| r["mpn"] == "HGYG-Z-2015-M6-L18")
        .unwrap();
    let want = if mount["quantity"]["count"] == 2 {
        "0.6244"
    } else {
        "0.3122"
    };
    assert_eq!(mount["extended"], want, "{mount}");
    assert_eq!(t["prices"]["total"], json!({"USD": "0.6349"}));
    // A series gone from the cache: no price, and why; the rest still priced.
    std::fs::remove_file(cache.path().join("components/jlcmc/EDLA.json")).unwrap();
    let v = call(
        &mut s,
        "bom.get",
        json!({"part": "frame", "flat": true, "prices": true}),
    )
    .unwrap();
    let e = v["flat"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["mpn"] == "EDLA-S1-M3-L8")
        .unwrap();
    assert_eq!(e["price_missing"], "not_synced");
    assert_eq!(v["prices"]["total"], json!({"USD": "0.6244"}));
    assert_eq!(v["prices"]["missing"], 1);
    // Prices never move the project.
    assert_eq!(
        call(
            &mut s,
            "bom.get",
            json!({"part": "frame", "flat": true, "format": "csv"})
        )
        .unwrap()["csv"],
        plain["csv"]
    );
}

/// ryucad 46.E: a part placed from its decoded part number alone, with
/// no components.json entry, updates by reading the part number again.
#[test]
fn a_decoded_part_with_no_table_entry_updates() {
    let (_dir, mut s) = crate::testing::fresh();
    let cache = tempfile::tempdir().unwrap();
    s.set_components_root(cache.path().join("components"));
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    call(
        &mut s,
        "components.place",
        json!({"source": "HGYG-Z-2015-M6-L18", "into": "frame",
        "dimensions": {"bore_depth": "6 mm"}}),
    )
    .unwrap();
    let v = call(
        &mut s,
        "components.update",
        json!({"part": "hgyg-z-2015-m6-l18", "dimensions": {"bore_depth": "7 mm"}}),
    )
    .unwrap();
    assert_eq!(v["changed"], json!(["bore_depth"]), "{v}");
    let f = call(
        &mut s,
        "feature.show",
        json!({"part": "hgyg-z-2015-m6-l18", "id": "component"}),
    )
    .unwrap();
    assert_eq!(f["dimensions"]["bore_depth"], "7 mm");
    assert_eq!(f["dimensions"]["diameter"], "20 mm");
    assert_eq!(f["series"], json!({"name": "HGYG", "size": "2015-M6"}));
    // Giving nothing changes nothing.
    let v = call(
        &mut s,
        "components.update",
        json!({"part": "hgyg-z-2015-m6-l18", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(v["changed"], json!([]), "{v}");
}

/// ryucad 46.D: components.update and components.families.
#[test]
fn a_component_updates_from_components_json_and_families_list_their_dimensions() {
    let (dir, mut s) = crate::testing::fresh();
    let write_table = |h: &str| {
        std::fs::write(
            dir.path().join("components.json"),
            crate::doc::canonical::to_string(&json!({"format": 1, "kind": "ryucad.components",
                "series": {"EDLA": {"family": "socket_head_screw", "supplier": "JLCMC",
                    "sizes": {"M3": {"head_diameter": "5.5 mm", "head_height": h,
                                     "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}})),
        )
        .unwrap();
    };
    write_table("3 mm");
    s.reload().unwrap();
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    )
    .unwrap();
    call(
        &mut s,
        "components.place",
        json!({"source": "EDLA-S1-M3-L8", "into": "frame",
        "series": "EDLA", "size": "M3", "dimensions": {"length": "8 mm"}}),
    )
    .unwrap();
    // components.json moving moves no placed part.
    write_table("3.2 mm");
    s.reload().unwrap();
    let f = call(
        &mut s,
        "feature.show",
        json!({"part": "edla-s1-m3-l8", "id": "component"}),
    )
    .unwrap();
    assert_eq!(f["dimensions"]["head_height"], "3 mm");
    // An update giving nothing reads the table again and keeps what was
    // given when placed (length isn't the table's).
    let v = call(
        &mut s,
        "components.update",
        json!({"part": "edla-s1-m3-l8", "dry_run": true}),
    )
    .unwrap();
    assert_eq!(v["changed"], json!(["head_height"]), "{v}");
    assert_eq!(v["dimensions"]["length"], "8 mm");
    // components.update reads it again; what it gives wins.
    let v = call(
        &mut s,
        "components.update",
        json!({"part": "edla-s1-m3-l8", "dimensions": {"length": "10 mm"}}),
    )
    .unwrap();
    assert_eq!(v["changed"], json!(["head_height", "length"]));
    let f = call(
        &mut s,
        "feature.show",
        json!({"part": "edla-s1-m3-l8", "id": "component"}),
    )
    .unwrap();
    assert_eq!(f["dimensions"]["head_height"], "3.2 mm");
    assert_eq!(f["dimensions"]["length"], "10 mm");
    // Every family, its dimensions and its thread.
    let fams = call(&mut s, "components.families", json!({})).unwrap();
    let names: Vec<&str> = fams["families"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["family"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "socket_head_screw",
            "button_head_screw",
            "countersunk_screw",
            "slot_t_nut",
            "press_in_nut",
            "rubber_mount",
            "hex_nut",
            "washer"
        ]
    );
    assert_eq!(
        fams["families"][5]["optional"],
        json!(["stud_length", "bore_depth"])
    );
}

/// Every answer #1637 names, in a millimetre project: no length is in
/// metres alone, and the plain metre keys have their siblings.
#[test]
fn lengths_come_in_the_projects_unit_too() {
    use crate::testing::{call, fresh};
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    for mut f in [
        json!({"type": "box", "id": "pl", "params": {"x": 40, "y": 40, "z": 12}}),
        json!({"type": "cylinder", "id": "c", "params": {"radius": 3, "height": 4},
               "placement": {"origin": [60, 0, 0]}}),
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 12]}}),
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
    let inspect = call(&mut s, "inspect", json!({"part": "p"})).unwrap();
    let holes = call(&mut s, "holes.list", json!({"part": "p"})).unwrap();
    let sketch = call(&mut s, "sketch.get", json!({"part": "p", "sketch": "t"})).unwrap();
    for (name, v) in [
        ("inspect", &inspect),
        ("holes", &holes),
        ("sketch get", &sketch),
    ] {
        if let Err(k) = crate::measure::check_units(v) {
            panic!("{name}: {k} has no sibling in the unit");
        }
    }
    // The bare metres the issue names have their siblings.
    let cyl = inspect["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["feature"] == "c")
        .unwrap();
    let side = cyl["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .unwrap();
    assert_eq!(side["surface"]["radius_value"], "3 mm");
    assert_eq!(cyl["bounds"]["max_value"], "(63 mm, 3 mm, 4 mm)");
    assert!(cyl["vertices"][0]["point_value"].is_string(), "{cyl}");
    let row = &holes["holes"][0];
    assert_eq!(row["depth"]["drill_value"], "18 mm", "{row}");
    assert_eq!(row["thread"]["pitch_value"], "1 mm", "{row}");
    assert_eq!(sketch["entities"]["p1"]["value"], "(20 mm, 20 mm)");
    assert_eq!(
        sketch["entities"]["p1"]["at_value"],
        "(20 mm, 20 mm, 12 mm)"
    );
    assert_eq!(sketch["frame"]["origin_value"], "(0 mm, 0 mm, 12 mm)");
}

/// #1944 (design 1685): a hole none of whose points meets the part is
/// refused `operation_no_effect`, each skipped point in `skipped`, and
/// nothing is written, dry run or not; `allow_no_effect` writes it with
/// its warning. One point of two on the part is written with one
/// warning; an edit that takes its last point off is refused, and an
/// edit of a hole that already changed nothing is not.
#[test]
fn no_effect_holes_off_the_part_are_refused_and_nothing_written() {
    let (dir, mut s) = crate::hole::tests::drilled();
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s",
               "ops": [{"op": "add", "id": "p5", "type": "point", "at": [40, 5]}]}),
    )
    .unwrap();
    let revision = |s: &mut Session| {
        let pid = Id::parse("p", "part").unwrap();
        s.project().part(&pid).unwrap().revision.clone()
    };
    let before = revision(&mut s);
    let hole = |id: &str, points: Value| {
        json!({"part": "p", "type": "hole", "id": id, "sketch": "s", "points": points,
               "diameter": 2, "depth": {"blind": 3}})
    };
    for dry in [false, true] {
        let mut h = hole("h", json!(["p5"]));
        h["dry_run"] = json!(dry);
        let e = call(&mut s, "feature.add", h).unwrap_err();
        assert_eq!(e.code, Code::OperationNoEffect, "{e}");
        assert_eq!(
            (&e.details["part"], &e.details["feature"]),
            (&json!("p"), &json!("h")),
            "{e}"
        );
        let skipped = e.details["skipped"].as_array().unwrap();
        assert_eq!(skipped.len(), 1, "{e}");
        assert_eq!(
            (&skipped[0]["code"], &skipped[0]["point"]),
            (&json!("feature_no_effect"), &json!("p5")),
            "{e}"
        );
        for k in ["at_m", "frame", "hint"] {
            assert!(skipped[0].get(k).is_some(), "{k}: {e}");
        }
        assert!(
            e.details["hint"]
                .as_str()
                .unwrap()
                .contains("--allow-no-effect")
        );
    }
    assert!(!dir.path().join("parts/p/features/h.json").exists());
    assert_eq!(revision(&mut s), before);
    // Said on purpose, it is written as before: ok, with the warning.
    let mut h = hole("h", json!(["p5"]));
    h["allow_no_effect"] = json!(true);
    let v = call(&mut s, "feature.add", h).unwrap();
    assert_eq!(v["warnings"][0]["code"], "feature_no_effect", "{v}");
    let file = std::fs::read_to_string(dir.path().join("parts/p/features/h.json")).unwrap();
    assert!(!file.contains("allow_no_effect"), "{file}");
    // An edit of a hole that already changes nothing is not refused.
    let v = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "diameter": 3}),
    )
    .unwrap();
    assert_eq!(v["warnings"][0]["code"], "feature_no_effect", "{v}");
    // One point on the part, one off: written, one warning.
    let v = call(&mut s, "feature.add", hole("h2", json!(["p1", "p5"]))).unwrap();
    let w = v["warnings"].as_array().unwrap();
    assert_eq!((w.len(), &w[0]["point"]), (1, &json!("p5")), "{v}");
    // Taking its last point on the part away is refused, the file kept.
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h2", "points": ["p5"]}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, &e.details["feature"]),
        (Code::OperationNoEffect, &json!("h2")),
        "{e}"
    );
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("parts/p/features/h2.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(file["points"], json!(["p1", "p5"]));
}

/// #1944 (design 1685, Q2420): every feature that applies tools alike: a
/// cut wholly off the part, a boolean whose tool lies off its target, and
/// a pattern whose every instance lands off the part are refused, and
/// written with `allow_no_effect`.
#[test]
fn no_effect_cuts_booleans_and_patterns_alike() {
    let (_dir, mut s) = crate::hole::tests::drilled();
    let refused = |s: &mut Session, f: Value| {
        let e = call(s, "feature.add", f.clone()).unwrap_err();
        assert_eq!(e.code, Code::OperationNoEffect, "{f}: {e}");
        assert_eq!(e.details["feature"], f["id"], "{e}");
        let mut f = f;
        f["allow_no_effect"] = json!(true);
        let v = call(s, "feature.add", f).unwrap();
        assert_eq!(v["warnings"][0]["code"], "feature_no_effect", "{v}");
    };
    refused(
        &mut s,
        json!({"part": "p", "type": "box", "id": "miss", "operation": "cut",
               "targets": ["b"], "params": {"x": 1, "y": 1, "z": 1},
               "placement": {"origin": [100, 100, 100]}}),
    );
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "far", "params": {"x": 1, "y": 1, "z": 1},
               "placement": {"origin": [100, 100, 100]}}),
    )
    .unwrap();
    refused(
        &mut s,
        json!({"part": "p", "type": "boolean", "id": "u", "op": "subtract",
               "target": "b", "tools": ["far"]}),
    );
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "h", "sketch": "s", "points": ["p1"],
               "diameter": 2, "depth": {"blind": 3}}),
    )
    .unwrap();
    refused(
        &mut s,
        json!({"part": "p", "type": "pattern", "id": "pat", "features": ["h"],
               "direction": "x", "spacing": 30, "count": 2}),
    );
}

/// Nothing reshapes one instance of a part yet, so the odd place is
/// made by hand: it keeps its own bodies, and the answer says so.
#[test]
fn a_place_unlike_its_part_keeps_its_own_bodies() {
    use crate::assembly::tests::{place_in, project};
    use crate::assembly::{Occurrence, path_text};
    use crate::doc::assembly::Rev;
    let (dir, mut s) = project();
    let r = dir.path();
    place_in(r, "frame", "b1", "bolt", json!("working"), [0.0; 3]);
    place_in(r, "frame", "b2", "bolt", json!("working"), [0.02, 0.0, 0.0]);
    place_in(r, "frame", "pl", "plate", json!("working"), [0.0; 3]);
    s.refresh().unwrap();
    let frame = Id::parse("frame", "part").unwrap();
    let model = s.model(&frame, &Rev::Working).unwrap();
    let mut places = model.occurrences.clone();
    let at = |k: &str| places.iter().position(|o| path_text(&o.path) == k).unwrap();
    let (odd, plate) = (at("b2"), at("pl"));
    let sum =
        |places: &[Occurrence]| super::view::summed_up(&frame, &places.iter().collect::<Vec<_>>());
    let same = sum(&places);
    places[odd].solids = places[plate].solids.clone();
    let v = sum(&places);
    assert_eq!(v["parts"], same["parts"], "the part's own are as they were");
    let own = &v["occurrences"][odd];
    let hash = |b: &Value| b[0]["hash"].clone();
    let of = |part: &str| {
        let parts = v["parts"].as_array().unwrap();
        parts.iter().find(|p| p["part"] == part).unwrap()["bodies"].clone()
    };
    assert_eq!(own["bodies"], of("plate"), "{own}");
    assert_ne!(hash(&own["bodies"]), hash(&of("bolt")));
    for (k, o) in v["occurrences"].as_array().unwrap().iter().enumerate() {
        assert_eq!(o.get("bodies").is_some(), k == odd, "{o}");
    }
    let says = "1 of the occurrences have bodies unlike their part's";
    let detail = |v: &Value| v["detail"].as_str().unwrap().contains(says);
    assert!(detail(&v) && !detail(&same), "{v}");
}

/// #2507: a request for a few of an assembly's occurrences read every
/// occurrence's path, twice, while it held the session, so a window that
/// asks for a large assembly's meshes a few at a time paid for all of it
/// each time. It reads those asked for.
#[test]
fn meshes_of_a_few_occurrences_look_at_a_few() {
    use crate::assembly::looked;
    let (_dir, mut s) = crate::assembly::tests::project();
    let sub = json!({"part": "sub", "kind": "assembly"});
    call(&mut s, "part.create", sub).unwrap();
    let mut add = |part: &str, id: &str, of: &str| {
        let of = json!({"part": part, "type": "instance", "id": id, "of": of});
        call(&mut s, "feature.add", of).unwrap();
    };
    for i in 0..20 {
        add("sub", &format!("i{i}"), ["bolt", "plate"][i % 2]);
    }
    for i in 0..20 {
        add("frame", &format!("s{i}"), "sub");
    }
    let all = call(&mut s, "mesh.get", json!({"part": "frame"})).unwrap();
    let all: Vec<Value> = all["occurrences"].as_array().unwrap().clone();
    assert_eq!(all.len(), 400);
    let ask = |s: &mut Session, few: &[&str]| {
        let only = wanted(
            None,
            &few.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>(),
        );
        looked::take();
        mesh_pending(s, "frame", only.as_ref(), None);
        let v = call(s, "mesh.get", json!({"part": "frame", "features": few}));
        (v, looked::take())
    };
    // The first makes the lookup.
    let few = ["s7/i3", "s19/i19", "s2/i10", "s2/i9", "s0/i0"];
    ask(&mut s, &few).0.unwrap();
    let (v, read) = ask(&mut s, &few);
    let v = v.unwrap();
    // In the model's order, whatever the request's, as the whole answer has
    // them; each body once, labelled by the first that places it.
    let want: Vec<&Value> = all
        .iter()
        .filter(|o| few.contains(&o["path"].as_str().unwrap()))
        .collect();
    assert_eq!(
        v["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        want
    );
    let labels: Vec<&Value> = (v["bodies"].as_array().unwrap().iter())
        .map(|b| &b["feature"])
        .collect();
    assert_eq!(labels, [&json!("s0/i0/shank"), &json!("s2/i9/slab")]);
    assert!(read < 40, "read {read} paths of 400 for five");
    // The first path that places nothing is named: a subassembly's, one
    // that only starts as an occurrence's does, one that goes on past it.
    for bad in ["s7", "s7/i", "s7/i3/shank", "s7/i33", "/s7/i3", "x"] {
        let (v, read) = ask(&mut s, &["s7/i3", bad, "zz"]);
        let e = v.unwrap_err();
        assert_eq!(
            (e.code, &e.details["occurrence"]),
            (Code::NotFound, &json!(bad))
        );
        assert!(read < 40, "read {read} paths of 400 to refuse {bad}");
    }
    // An edit makes another model, with a lookup of its own.
    let gone = json!({"part": "sub", "id": "i3"});
    call(&mut s, "feature.delete", gone).unwrap();
    let e = ask(&mut s, &few).0.unwrap_err();
    assert_eq!(e.details["occurrence"], "s7/i3");
    let v = ask(&mut s, &["s7/i4"]).0.unwrap();
    assert_eq!(v["occurrences"][0]["path"], "s7/i4");
}
