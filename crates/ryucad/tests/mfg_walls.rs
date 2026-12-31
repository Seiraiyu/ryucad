//! No round wall goes unexplained (review of ryumfg 1.A): every inward
//! curved face of a part is a hole's, said not to be judged, or passed
//! over by a rule `Passed` names, and a cylinder passed over as a corner
//! is held to points around its axis, worked out apart from the rules.

mod common;

use common::{must, project};
use rayon::prelude::*;
use ryucad::doc::id::Id;
use ryucad::mfg::facts;
use ryucad::session::Session;
use ryucad::solid::Solids;
use ryukei::geom::{
    Axis, Circle2, Curve2, Frame, Frame2, KnotVector, Line2, NurbsCurve2, Point2, Point3, Surface,
    Vector2, Vector3,
};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::math;
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude, revolve};
use ryukei::topo::{Body, FaceId, Sense};
use ryumfg::{Holes, Passed};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn id(p: &str) -> Id {
    Id::parse(p, "part").unwrap()
}

fn add(s: &mut Session, mut f: Value) {
    f["part"] = json!("p");
    must(s, "feature.add", f);
}

/// Cuts `params` of a `kind` out of `b`, at `at`.
fn cut(s: &mut Session, name: &str, kind: &str, params: Value, at: [f64; 3]) {
    add(
        s,
        json!({"type": kind, "id": name, "operation": "cut", "targets": ["b"],
        "params": params, "placement": {"origin": at}}),
    );
}

/// Part `p`, a 40 mm cube `b` from the origin.
fn cube(s: &mut Session) {
    add(
        s,
        json!({"type": "box", "id": "b", "params": {"x": 40, "y": 40, "z": 40}}),
    );
}

/// What the hole rules say: a turned part is held to no others.
fn check(s: &mut Session, part: &str) -> Value {
    let ask = json!({"part": part, "process": "cnc", "method": "turned"});
    let mut v = must(s, "mfg.check", ask);
    let rules = v["rules"].as_array_mut().unwrap();
    rules.retain(|r| r["why"].is_null());
    assert_eq!(rules.len(), 3);
    v
}

/// The thread rule's row says how many walls it couldn't tell of.
fn not_judged(v: &Value) -> u64 {
    let rows = v["rules"].as_array().unwrap();
    let row = rows.iter().find(|r| r["rule"] == "thread_depth").unwrap();
    let all = row["not_judged"].as_array().into_iter().flatten();
    all.map(|n| n["count"].as_u64().unwrap()).sum()
}

/// Whether `face` curves inwards somewhere: along a triangle's side its
/// normals close in on each other.
fn hollow(body: &Body) -> BTreeSet<FaceId> {
    let m = tessellate(body, &MeshParams::new(1e-4, 0.2)).unwrap();
    let mut out = BTreeSet::new();
    for f in &m.faces {
        let sides = m.triangles[f.triangles.start as usize..f.triangles.end as usize]
            .iter()
            .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]);
        let inward = |(a, b): (u32, u32)| {
            let (a, b) = (m.corners[a as usize], m.corners[b as usize]);
            let d = m.positions[b.position as usize] - m.positions[a.position as usize];
            let n = b.normal.get() - a.normal.get();
            n.length() > 0.02 && d.dot(n) < -0.5 * d.length() * n.length()
        };
        if sides.into_iter().any(inward) {
            out.insert(f.face);
        }
    }
    out
}

/// Whether the wall `face`, a cylinder, looks at itself across the air at
/// some height: places on it that don't fit in half a turn, with nothing
/// between them and the axis.
fn opposed(body: &Body, face: FaceId, probes: u32) -> bool {
    let f = body.face(face).unwrap();
    let Some(Surface::Cylinder(k)) = body.surface(f.surface) else {
        return false;
    };
    let r = k.radius();
    let frame = body.surface(f.surface).unwrap().frame().unwrap();
    let (o, u) = (frame.origin(), frame.z().get());
    let (x, y) = (frame.x().get(), frame.y().get());
    let along: Vec<f64> = body
        .face_loops(face)
        .flat_map(|l| body.loop_fins(l))
        .map(|n| (body.vertex(body.fin_start(n).unwrap()).unwrap().point - o).dot(u))
        .collect();
    let lo = along.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let inside = |h: f64, d: Vector3, r: f64| {
        matches!(
            point_in_body(body, o + u * h + d * r),
            Ok(Inclusion::Inside)
        )
    };
    const N: usize = 36;
    [0.13, 0.5, 0.87].iter().any(|k| {
        let h = lo + (hi - lo) * k;
        let on: Vec<bool> = (0..N)
            .map(|i| {
                let (sin, cos) = math::sin_cos(0.01 + i as f64 * std::f64::consts::TAU / N as f64);
                let d = x * cos + y * sin;
                inside(h, d, r * 1.002)
                    && !(0..probes)
                        .any(|k| inside(h, d, r * (0.998 - f64::from(k) / f64::from(probes))))
            })
            .collect();
        // The longest run of directions with no wall.
        let (mut run, mut most) = (0, 0);
        for i in 0..2 * N {
            run = if on[i % N] { 0 } else { run + 1 };
            most = most.max(run);
        }
        most < N / 2 - 1
    })
}

/// Holds every inward curved face of `part` to its explanation.
fn explained(s: &mut Session, part: &str) -> Holes {
    let h = facts::holes(s, &id(part)).unwrap();
    let mut said: Vec<&str> = h
        .holes
        .iter()
        .flat_map(|x| &x.members)
        .map(String::as_str)
        .collect();
    said.extend(h.unsure.iter().flat_map(|x| &x.members).map(String::as_str));
    said.extend(h.passed.iter().map(|x| x.0.as_str()));
    let names: BTreeSet<&str> = said.iter().copied().collect();
    assert_eq!(names.len(), said.len(), "{part}: a wall is explained twice");
    let solids = Solids::of(s.project().part(&id(part)).unwrap());
    let built = s.rebuilt(&id(part)).unwrap().clone();
    for x in built.shown(&solids) {
        let Some((_, b)) = x.state else { continue };
        if h.unsure
            .iter()
            .any(|u| u.whole && u.features.contains(&x.solid.to_string()))
        {
            continue;
        }
        for f in hollow(&b.body) {
            let name = format!("{part}/{}/{}", x.solid, b.body.face(f).unwrap().name);
            assert!(
                names.contains(name.as_str()),
                "{name} is in no answer: {h:?}"
            );
        }
        let corners: Vec<(FaceId, String)> = b
            .body
            .faces()
            .filter(|f| b.body.face(*f).unwrap().sense != Sense::Forward)
            .map(|f| {
                let name = b.body.face(f).unwrap().name.to_string();
                (f, format!("{part}/{}/{name}", x.solid))
            })
            .filter(|(_, n)| {
                h.passed
                    .iter()
                    .any(|(p, why)| p == n && matches!(why, Passed::HalfTurn | Passed::Curved))
            })
            .collect();
        let missed: Vec<&String> = corners
            .par_iter()
            // Few probes first, then as many as see a thin ring.
            .filter(|(f, _)| opposed(&b.body, *f, 3) && opposed(&b.body, *f, 60))
            .map(|(_, n)| n)
            .collect();
        assert!(missed.is_empty(), "passed over as corners: {missed:?}");
        silent(&b.body, &format!("{part}/{}", x.solid), &h);
    }
    h
}

/// Only what is proven is let go without a word: the rest is counted.
fn silent(body: &Body, prefix: &str, h: &Holes) {
    let why = |f: FaceId| {
        let name = format!("{prefix}/{}", body.face(f).unwrap().name);
        h.passed.iter().find(|p| p.0 == name).map(|p| p.1)
    };
    let m = tessellate(body, &MeshParams::new(1e-4, 0.1)).unwrap();
    for f in &m.faces {
        let Some(why) = why(f.face) else { continue };
        let surface = body.surface(body.face(f.face).unwrap().surface).unwrap();
        let normals: Vec<Vector3> = m.corners[f.corners.start as usize..f.corners.end as usize]
            .iter()
            .map(|c| c.normal.get())
            .collect();
        // The normals' greatest angle to the first of them.
        let turn = normals
            .iter()
            .map(|n| (*n - normals[0]).length())
            .fold(0.0, f64::max);
        let proven = match why {
            Passed::Feature | Passed::Curved => true,
            Passed::Point => matches!(surface, Surface::Cone(_)),
            Passed::NotStraight => match surface {
                Surface::Sphere(_) => true,
                Surface::Torus(_) | Surface::Pipe(_) => turn > 0.1,
                _ => false,
            },
            Passed::Flat => turn < 0.11,
            Passed::HalfTurn | Passed::NotRound | Passed::Bent | Passed::Recess => {
                h.counted.get(&why).is_some_and(|n| *n > 0)
            }
        };
        assert!(
            proven,
            "{prefix}: a wall let go as {why:?} without a word: {h:?}"
        );
    }
}

/// The review's bores: slit out of one side, and out of both, so neither
/// half is more than half a turn.
#[test]
fn a_bore_slit_through_both_sides_isnt_passed_over() {
    for (width, sides) in [(0.2, 1), (0.2, 2), (1.0, 2), (2.5, 2)] {
        let (_dir, mut s) = project();
        cube(&mut s);
        cut(
            &mut s,
            "bore",
            "cylinder",
            json!({"radius": 1.5, "height": 40}),
            [20.0, 20.0, 0.0],
        );
        let x = if sides == 2 { 8.0 } else { 20.0 };
        let slit = json!({"x": 32.0 - x, "y": width, "z": 40});
        cut(&mut s, "slit", "box", slit, [x, 20.0 - width / 2.0, 0.0]);
        let h = explained(&mut s, "p");
        assert_eq!(
            (h.holes.len(), h.unsure.len()),
            (0, 1),
            "{width} {sides}: {h:?}"
        );
        assert_eq!(h.unsure[0].members.len(), sides, "{h:?}");
        assert_eq!(h.unsure[0].features, ["bore"]);
        let v = check(&mut s, "p");
        assert_eq!(v["verdict"], "cannot_say", "{v}");
        assert_eq!(not_judged(&v), 1, "{v}");
    }
}

/// A bore's half pipe left on the far side of a groove belongs to the bore
/// that lines up with it.
#[test]
fn a_half_pipe_in_line_with_a_bore_isnt_passed_over() {
    let (_dir, mut s) = project();
    cube(&mut s);
    cut(
        &mut s,
        "bore",
        "cylinder",
        json!({"radius": 1.5, "height": 40}),
        [20.0, 20.0, 0.0],
    );
    cut(
        &mut s,
        "groove",
        "box",
        json!({"x": 40, "y": 40, "z": 10}),
        [0.0, 0.0, 15.0],
    );
    cut(
        &mut s,
        "side",
        "box",
        json!({"x": 20, "y": 40, "z": 15}),
        [20.0, 0.0, 25.0],
    );
    let h = explained(&mut s, "p");
    assert_eq!((h.holes.len(), h.unsure.len()), (1, 1), "{h:?}");
}

#[test]
fn a_tapered_bore_cant_be_said_and_a_countersink_can() {
    let (_dir, mut s) = project();
    cube(&mut s);
    let taper = json!({"radius": 1.6, "top_radius": 1.5, "height": 40});
    cut(&mut s, "taper", "cone", taper, [20.0, 20.0, 0.0]);
    let h = explained(&mut s, "p");
    assert_eq!((h.holes.len(), h.unsure.len()), (0, 1), "{h:?}");
    assert!(h.unsure[0].reason.contains("tapered"), "{h:?}");
    assert_eq!(h.unsure[0].features, ["taper"]);
    let v = check(&mut s, "p");
    assert_eq!(
        (&v["verdict"], not_judged(&v)),
        (&json!("cannot_say"), 1),
        "{v}"
    );
    // A 90 degree countersink on a cut circle is the hole's mouth.
    let (_dir, mut s) = project();
    cube(&mut s);
    cut(
        &mut s,
        "bore",
        "cylinder",
        json!({"radius": 2, "height": 40}),
        [20.0, 20.0, 0.0],
    );
    let sink = json!({"radius": 5, "top_radius": 1, "height": 4});
    cut(&mut s, "sink", "cone", sink, [20.0, 20.0, 0.0]);
    let h = explained(&mut s, "p");
    assert_eq!((h.holes.len(), h.unsure.len()), (1, 0), "{h:?}");
    assert!(h.passed.iter().any(|p| p.1 == Passed::Point), "{h:?}");
}

/// The three curved slots of a turntable: their outer sides lie on one
/// axis and go most of the way round it, but there is material between.
#[test]
fn curved_slots_about_a_centre_arent_a_hole() {
    let (_dir, mut s) = project();
    cube(&mut s);
    cut(
        &mut s,
        "ring",
        "cylinder",
        json!({"radius": 15, "height": 40}),
        [20.0, 20.0, 0.0],
    );
    let join = |s: &mut Session, name: &str, kind: &str, params: Value, at: [f64; 3]| {
        add(
            s,
            json!({"type": kind, "id": name, "operation": "join", "targets": ["b"],
            "params": params, "placement": {"origin": at}}),
        );
    };
    let bar = json!({"x": 36, "y": 4, "z": 40});
    join(&mut s, "bar", "box", bar, [2.0, 18.0, 0.0]);
    join(
        &mut s,
        "hub",
        "cylinder",
        json!({"radius": 9, "height": 40}),
        [20.0, 20.0, 0.0],
    );
    let h = explained(&mut s, "p");
    assert_eq!((h.holes.len(), h.unsure.len()), (0, 0), "{h:?}");
    let curved = h.passed.iter().filter(|p| p.1 == Passed::Curved).count();
    assert_eq!(curved, 2, "{h:?}");
    assert_eq!(check(&mut s, "p")["verdict"], "clear");
}

/// The same with a ring of material between the slots and a bore, down to
/// 0.4 mm thick: proven from where a line crosses it, wherever it lies.
#[test]
fn a_thin_ring_between_slots_and_a_bore_is_seen() {
    for (ring, bore) in [
        (13.0, 12.0),
        (12.0, 11.0),
        (10.0, 9.2),
        (14.4, 14.0),
        (6.0, 5.0),
        (4.0, 3.5),
    ] {
        let (_dir, mut s) = project();
        cube(&mut s);
        let round = |r: f64| json!({"radius": r, "height": 40});
        cut(&mut s, "slots", "cylinder", round(15.0), [20.0, 20.0, 0.0]);
        for (kind, name, params, at) in [
            (
                "box",
                "bar",
                json!({"x": 36, "y": 2, "z": 40}),
                [2.0, 19.0, 0.0],
            ),
            ("cylinder", "ring", round(ring), [20.0, 20.0, 0.0]),
        ] {
            add(
                &mut s,
                json!({"type": kind, "id": name, "operation": "join", "targets": ["b"],
                "params": params, "placement": {"origin": at}}),
            );
        }
        cut(&mut s, "bore", "cylinder", round(bore), [20.0, 20.0, 0.0]);
        let h = explained(&mut s, "p");
        assert_eq!(
            (h.holes.len(), h.unsure.len()),
            (1, 0),
            "{ring} {bore}: {h:?}"
        );
        assert_eq!(check(&mut s, "p")["verdict"], "clear");
    }
}

/// Another face of the body closes the opening, however near the wall it
/// is: 0.02 mm of open space, or 5 microns, too near for a point just off
/// the wall to be in it. Without that ring the same walls may be a hole's.
#[test]
fn a_ring_against_a_wall_closes_it() {
    for ring in [Some(14.98), Some(14.995), None] {
        let (_dir, mut s) = project();
        cube(&mut s);
        let round = |r: f64| json!({"radius": r, "height": 40});
        cut(&mut s, "slots", "cylinder", round(15.0), [20.0, 20.0, 0.0]);
        let mut join = |kind: &str, name: &str, params: Value, at: [f64; 3]| {
            add(
                &mut s,
                json!({"type": kind, "id": name, "operation": "join", "targets": ["b"],
                "params": params, "placement": {"origin": at}}),
            );
        };
        for (name, x) in [("left", 4.0), ("right", 32.0)] {
            join(
                "box",
                name,
                json!({"x": 4, "y": 2, "z": 40}),
                [x, 19.0, 0.0],
            );
        }
        if let Some(r) = ring {
            join("cylinder", "ring", round(r), [20.0, 20.0, 0.0]);
            cut(&mut s, "bore", "cylinder", round(12.0), [20.0, 20.0, 0.0]);
        }
        let h = explained(&mut s, "p");
        let curved = h.passed.iter().filter(|p| p.1 == Passed::Curved).count();
        match ring {
            Some(_) => assert_eq!((curved, h.unsure.len()), (2, 0), "{ring:?}: {h:?}"),
            None => assert_eq!((curved, h.unsure.len()), (0, 1), "{h:?}"),
        }
    }
}

/// Every digit, the letters whose sides go furthest round, and round dots,
/// cut into a plate and raised on it, in the default font and one of the
/// project's: they are let go by their shape, through STEP too, and a slit
/// bore as shallow as they are, beside them, is not.
fn lettered(font: Option<&str>, raised: bool) {
    let (dir, mut s) = project();
    let build = |s: &mut Session, mut f: Value| {
        f["part"] = json!("p");
        must(s, "feature.add", f);
    };
    build(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 200, "y": 40, "z": 5}}),
    );
    build(
        &mut s,
        json!({"type": "sketch", "id": "s", "placement": {"origin": [0, 0, 5]}}),
    );
    let mut text = json!({"op": "add", "type": "text", "id": "t1", "height": "5 mm",
        "text": LETTERS, "at": [10, 35], "valign": "top"});
    if let Some(font) = font {
        std::fs::create_dir_all(dir.path().join("fonts")).unwrap();
        std::fs::copy(font, dir.path().join("fonts/f.ttf")).unwrap();
        s.refresh().unwrap();
        text["font"] = json!("fonts/f.ttf");
    }
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [text, {"op": "add", "type": "fix", "a": "p1"}]}),
    );
    let (operation, reverse) = if raised {
        ("join", false)
    } else {
        ("cut", true)
    };
    build(
        &mut s,
        json!({"type": "extrude", "id": "e", "sketch": "s", "operation": operation,
        "targets": ["b"], "reverse": reverse, "extent": {"type": "blind", "length": "0.5 mm"}}),
    );
    let file = dir.path().join("p.step");
    let back = |s: &mut Session, name: &str| {
        must(s, "export", json!({"part": "p", "out": file}));
        must(
            s,
            "import",
            json!({"path": file, "part": name, "solid": true}),
        );
    };
    back(&mut s, "back");
    for part in ["p", "back"] {
        let h = explained(&mut s, part);
        assert_eq!(
            (h.holes.len(), h.unsure.len()),
            (0, 0),
            "{part}: {:?}",
            h.unsure
        );
        assert!(h.passed.iter().any(|p| p.1 == Passed::NotRound), "{h:?}");
        let v = check(&mut s, part);
        assert_eq!(v["verdict"], "clear");
        // The round dots aren't lost: each rule has one line with them all.
        let dots = h.counted.contains_key(&Passed::Recess);
        assert!(font.is_some() || raised || dots, "{h:?}");
        for r in v["rules"].as_array().unwrap() {
            let lines = r["not_judged"].as_array().map_or(0, Vec::len);
            assert_eq!(lines, h.counted.len(), "{r}");
        }
        assert_eq!(not_judged(&v), h.counted.values().sum::<usize>() as u64);
    }
    // As shallow as the text, and slit through both sides.
    cut(
        &mut s,
        "bore",
        "cylinder",
        json!({"radius": 2, "height": 1}),
        [185.0, 20.0, 4.5],
    );
    cut(
        &mut s,
        "slit",
        "box",
        json!({"x": 12, "y": 0.5, "z": 1}),
        [179.0, 19.75, 4.5],
    );
    back(&mut s, "again");
    for part in ["p", "again"] {
        let h = explained(&mut s, part);
        assert_eq!((h.holes.len(), h.unsure.len()), (0, 1), "{part}: {h:?}");
        assert_eq!(h.unsure[0].members.len(), 2, "{h:?}");
        let v = check(&mut s, part);
        assert_eq!(v["verdict"], "cannot_say");
        // It names the faces.
        for f in v["findings"].as_array().unwrap() {
            let said = f["message"].as_str().unwrap();
            let all = h.unsure[0]
                .members
                .iter()
                .all(|m| said.contains(m.as_str()));
            assert!(all, "{said}");
        }
    }
}

/// In a debug build, one of each shape.
const LETTERS: &str = match cfg!(debug_assertions) {
    true => "S/N 069\nCe@:;",
    false => "S/N 0123456789\nCGJOQSU&@%.:;?!\nabcdeghjmnopqsu",
};

const MONO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ryu-app/fonts/JetBrainsMono-Regular.ttf"
);

#[test]
fn engraved_text_isnt_a_hole() {
    lettered(None, false);
}

#[test]
fn raised_text_isnt_a_hole() {
    lettered(None, true);
}

#[test]
fn engraved_text_in_another_font_isnt_a_hole() {
    lettered(Some(MONO), false);
}

#[test]
fn raised_text_in_another_font_isnt_a_hole() {
    lettered(Some(MONO), true);
}

/// A shallow spline-walled bore slit through both sides is no recess: it
/// isn't whole. Whole, with a flat floor, it is.
#[test]
fn a_shallow_spline_bore_is_a_recess_only_when_whole() {
    for slit in [false, true] {
        let (_dir, mut s) = project();
        let path = occt("data/occt/nurbs_cylinder.stp");
        must(
            &mut s,
            "import",
            json!({"path": path, "part": "q", "solid": true}),
        );
        let tool = s
            .project()
            .part(&id("q"))
            .unwrap()
            .features
            .keys()
            .next()
            .unwrap()
            .to_string();
        let mut build = |mut f: Value| {
            f["part"] = json!("q");
            must(&mut s, "feature.add", f);
        };
        // Its top is just above the tool's foot.
        build(
            json!({"type": "box", "id": "plate", "params": {"x": 60, "y": 60, "z": 30},
            "placement": {"origin": [-30, -30, -29]}}),
        );
        build(
            json!({"type": "boolean", "id": "cut", "op": "subtract", "target": "plate", "tools": [tool]}),
        );
        if slit {
            build(
                json!({"type": "box", "id": "slit", "operation": "cut", "targets": ["plate"],
                "params": {"x": 60, "y": 0.5, "z": 1}, "placement": {"origin": [-30, -0.25, 0]}}),
            );
        }
        let h = explained(&mut s, "q");
        let recess = h.passed.iter().any(|p| p.1 == Passed::Recess);
        assert_eq!(
            (h.unsure.len(), recess),
            (usize::from(slit), !slit),
            "{h:?}"
        );
    }
}

fn occt(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests")
        .join(name)
}

/// A plate with a hole whose wall is a spline surface, and the same after
/// a trip through STEP.
#[test]
fn a_hole_with_a_spline_wall_cant_be_said() {
    let (dir, mut s) = project();
    let path = occt("data/occt/nurbs_cylinder.stp");
    let v = must(
        &mut s,
        "import",
        json!({"path": path, "part": "q", "solid": true}),
    );
    let tool = s
        .project()
        .part(&id("q"))
        .unwrap()
        .features
        .keys()
        .next()
        .unwrap()
        .to_string();
    let mut build = |mut f: Value| {
        f["part"] = json!("q");
        must(&mut s, "feature.add", f);
    };
    build(
        json!({"type": "box", "id": "plate", "params": {"x": 30, "y": 30, "z": 10},
        "placement": {"origin": [-15, -15, 1]}}),
    );
    build(
        json!({"type": "boolean", "id": "cut", "op": "subtract", "target": "plate", "tools": [tool]}),
    );
    let file = dir.path().join("p.step");
    must(&mut s, "export", json!({"part": "q", "out": file}));
    must(
        &mut s,
        "import",
        json!({"path": file, "part": "back", "solid": true}),
    );
    for part in ["q", "back"] {
        let h = explained(&mut s, part);
        assert_eq!((h.holes.len(), h.unsure.len()), (0, 1), "{part}: {h:?} {v}");
        assert!(h.unsure[0].members[0].starts_with(part), "{h:?}");
        assert!(h.unsure[0].reason.contains("free-form"), "{h:?}");
        let v = check(&mut s, part);
        assert_eq!(
            (&v["verdict"], not_judged(&v)),
            (&json!("cannot_say"), 1),
            "{v}"
        );
    }
}

/// Seeded bores, straight or tapered, blind or through, slit out of none
/// to four sides by less than their width: where what is left of one
/// doesn't fit in half a turn, it is judged or said not to be.
#[test]
fn seeded_bores_are_never_passed_over() {
    let mut seed = 0x5eed_u64;
    let mut roll = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let seeds = if cfg!(debug_assertions) { 24 } else { 200 };
    let mut held = 0;
    for case in 0..seeds {
        let (_dir, mut s) = project();
        cube(&mut s);
        let r = 1.0 + roll(40) as f64 / 10.0;
        let z = [0.0, 10.0][roll(2) as usize];
        let at = [15.0 + roll(10) as f64, 15.0 + roll(10) as f64, z];
        let taper = roll(3) == 0;
        let (kind, params) = match taper {
            true => (
                "cone",
                json!({"radius": r, "top_radius": r * 1.1, "height": 40.0 - z}),
            ),
            false => ("cylinder", json!({"radius": r, "height": 40.0 - z})),
        };
        cut(&mut s, "bore", kind, params, at);
        let mut slits = 0;
        // Which degrees round it a slit takes all the way down.
        let mut gone = [false; 360];
        for side in 0..4 {
            if roll(2) == 0 {
                continue;
            }
            slits += 1;
            let w = r * (0.1 + roll(16) as f64 / 10.0);
            let low = [0.0, 0.0, z, 20.0][roll(4) as usize];
            let (size, from) = match side {
                0 => ([12.0, w], [at[0], at[1] - w / 2.0]),
                1 => ([12.0, w], [at[0] - 12.0, at[1] - w / 2.0]),
                2 => ([w, 12.0], [at[0] - w / 2.0, at[1]]),
                _ => ([w, 12.0], [at[0] - w / 2.0, at[1] - 12.0]),
            };
            let slit = json!({"x": size[0], "y": size[1], "z": 40.0 - low});
            cut(
                &mut s,
                &format!("slit{side}"),
                "box",
                slit,
                [from[0], from[1], low],
            );
            let half = math::asin(w / (2.0 * r)).to_degrees();
            for (deg, gone) in gone.iter_mut().enumerate() {
                let off = (deg as f64 - [0.0, 180.0, 90.0, 270.0][side]).rem_euclid(360.0);
                *gone |= low <= z && off.min(360.0 - off) < half;
            }
        }
        let h = explained(&mut s, "p");
        let said = h.holes.len() + h.unsure.len();
        let (mut run, mut most) = (0, 0);
        for i in 0..720 {
            run = if gone[i % 360] { run + 1 } else { 0 };
            most = most.max(run);
        }
        if most > 178 {
            continue;
        }
        held += 1;
        assert!(
            said >= 1,
            "case {case}, r {r}, {slits} slits, taper {taper}: {h:?}"
        );
        let v = check(&mut s, "p");
        let judged = h.unsure.is_empty() && !taper;
        assert!(judged || v["verdict"] != "clear", "case {case}: {v}");
    }
    assert!(held > seeds * 3 / 4, "{held} of {seeds}");
}

/// Imports each file and holds its parts to their explanations. What the
/// whole check says of each, a mill's rules too, comes back by file and
/// part.
fn files(dir: &str, some: impl Fn(&str) -> bool) -> BTreeMap<String, String> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(occt(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "stp"))
        .filter(|p| some(p.file_name().unwrap().to_str().unwrap()))
        .collect();
    all.sort();
    assert!(!all.is_empty());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let said = std::sync::Mutex::new(BTreeMap::new());
    std::thread::scope(|t| {
        let (all, next, said) = (&all, &next, &said);
        for _ in 0..4 {
            t.spawn(move || {
                while let Some(p) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let (_dir, mut s) = project();
                    must(&mut s, "import", json!({"path": p, "solid": true}));
                    let parts: Vec<String> =
                        s.project().parts.keys().map(|p| p.to_string()).collect();
                    let mut solids = 0;
                    for part in parts {
                        // `project()`'s own part is empty.
                        if part != "p" {
                            let ask = json!({"part": part, "process": "cnc", "method": "milled"});
                            let v = common::call(&mut s, "mfg.check", ask);
                            let v = v.unwrap_or_else(|e| e.details);
                            let name = p.file_stem().unwrap().to_string_lossy();
                            let line = common::mfg::line(&v);
                            said.lock().unwrap().insert(format!("{name}/{part}"), line);
                        }
                        let h = explained(&mut s, &part);
                        let whole = h.unsure.iter().any(|u| u.whole);
                        solids += usize::from(!whole || !h.holes.is_empty());
                        let mut n = BTreeMap::new();
                        for x in &h.passed {
                            *n.entry(x.1).or_insert(0) += 1;
                        }
                        eprintln!(
                            "{} {part}: {} holes, {} unsure {:?}, passed {n:?}",
                            p.file_name().unwrap().display(),
                            h.holes.len(),
                            h.unsure.len(),
                            h.unsure.iter().map(|u| &u.reason).collect::<BTreeSet<_>>(),
                        );
                    }
                    // A file of sheets alone would prove nothing.
                    let sheet = p.ends_with("offset_sheet.stp");
                    assert!(sheet || solids > 0, "{}: no solid", p.display());
                }
            });
        }
    });
    said.into_inner().unwrap()
}

#[test]
fn every_wall_of_the_files_occt_wrote_is_explained() {
    files("data/occt", |_| true);
}

/// NIST's machined test parts, committed with ryustep.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn every_wall_of_the_nist_parts_is_explained() {
    let said = files("corpus", |_| true);
    let table = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/mfg-nist.txt");
    let update = std::env::var_os("UPDATE_MANIFEST").is_some();
    let changed = common::mfg::hold(&table, &said, &[], update);
    assert!(changed.is_empty(), "{}", changed.join("\n"));
}

/// A closed curve, millimetres, in pieces each smooth over `0..=1`, with
/// its derivative.
type Piece = Box<dyn Fn(f64) -> ([f64; 2], [f64; 2])>;
type Pieces = Vec<Piece>;

/// `r` round with `lobes` lobes `off` of it high.
fn lobed(r: f64, lobes: u32, off: f64, pieces: u32) -> Pieces {
    let n = f64::from(lobes);
    (0..pieces)
        .map(|i| {
            let (from, span) = (
                TAU * f64::from(i) / f64::from(pieces),
                TAU / f64::from(pieces),
            );
            Box::new(move |t: f64| {
                let a = from + span * t;
                let ((sin, cos), (ns, nc)) = (math::sin_cos(a), math::sin_cos(n * a));
                let (q, dq) = (r * (1.0 + off * nc), -r * off * n * ns * span);
                (
                    [q * cos, q * sin],
                    [dq * cos - q * sin * span, dq * sin + q * cos * span],
                )
            }) as Piece
        })
        .collect()
}

/// Two bores of radius `r`, their axes `apart`.
fn merged(r: f64, apart: f64) -> Pieces {
    // Where they cross, seen from the right one.
    let open = math::acos(-apart / (2.0 * r));
    [(0.0, apart / 2.0), (PI, -apart / 2.0)]
        .into_iter()
        .map(|(turn, x)| {
            Box::new(move |t: f64| {
                let (sin, cos) = math::sin_cos(turn - open + 2.0 * open * t);
                (
                    [x + r * cos, r * sin],
                    [-r * sin * 2.0 * open, r * cos * 2.0 * open],
                )
            }) as Piece
        })
        .collect()
}

/// How a drawn loop's curves become faces.
#[derive(Clone, Copy, Debug, PartialEq)]
enum As {
    /// One spline: a kink is a knot.
    One,
    /// A spline each.
    Each,
}

/// A cubic spline through `pieces`, 24 spans each: closed when there is
/// `closed`, and then with a corner between two pieces.
fn spline(pieces: &[Piece], at: [f64; 2], closed: bool) -> Curve2 {
    const N: usize = 24;
    let place = |[x, y]: [f64; 2]| Point2::new((at[0] + x) * 1e-3, (at[1] + y) * 1e-3);
    let corner = if pieces.len() > 1 { 3 } else { 2 };
    let (mut points, mut knots, mut mults) = (Vec::new(), Vec::new(), Vec::new());
    for (i, f) in pieces.iter().enumerate() {
        for k in 0..N {
            let (a, b) = (k as f64 / N as f64, (k + 1) as f64 / N as f64);
            let (([ax, ay], [au, av]), ([bx, by], [bu, bv])) = (f(a), f(b));
            let h = 1.0 / (3.0 * N as f64);
            if k == 0 && (!closed || corner == 3) {
                points.push(place([ax, ay]));
            }
            points.push(place([ax + au * h, ay + av * h]));
            points.push(place([bx - bu * h, by - bv * h]));
            knots.push(i as f64 + a);
            mults.push(if k == 0 { corner } else { 2 });
        }
    }
    knots.push(pieces.len() as f64);
    mults.push(corner);
    let knots = match closed {
        true => {
            // A period's control points begin in the span before it.
            points.rotate_right(2);
            KnotVector::periodic(3, &knots, &mults)
        }
        false => {
            points.push(place(pieces[pieces.len() - 1](1.0).0));
            mults[0] = 4;
            *mults.last_mut().unwrap() = 4;
            KnotVector::clamped(3, &knots, &mults)
        }
    };
    let c = NurbsCurve2::new(knots.unwrap(), points, None).unwrap();
    let off = (c.point(0.3) - place(pieces[0](0.3).0)).length();
    assert!(off < 1e-6, "{off} off the shape");
    Curve2::Nurbs2(Arc::new(c))
}

/// `pieces` round `at` as a loop of a profile.
fn drawn(pieces: &Pieces, at: [f64; 2], how: As) -> Vec<(Curve2, f64, f64)> {
    match how {
        As::One => vec![(spline(pieces, at, true), 0.0, pieces.len() as f64)],
        As::Each => pieces
            .chunks(1)
            .map(|p| (spline(p, at, false), 0.0, 1.0))
            .collect(),
    }
}

/// An oval of `a` by `b` (half its widths) from four arcs that run on into
/// each other.
fn arcs(a: f64, b: f64, at: [f64; 2]) -> Vec<(Curve2, f64, f64)> {
    let r = 0.8 * b;
    let big = ((a - r) * (a - r) + b * b - r * r) / (2.0 * (b - r));
    let (m, k) = (a - r, big - b);
    // Where the right end's arc meets the top's, seen from its centre.
    let t = math::atan2(k, m);
    let arc = |x: f64, y: f64, r: f64, from: f64, to: f64| {
        let o = Point2::new((at[0] + x) * 1e-3, (at[1] + y) * 1e-3);
        let f = Frame2::new(o, Vector2::new(1.0, 0.0), true).unwrap();
        (
            Curve2::Circle2(Circle2::new(f, r * 1e-3).unwrap()),
            from,
            to,
        )
    };
    vec![
        arc(m, 0.0, r, -t, t),
        arc(0.0, -k, big, t, PI - t),
        arc(-m, 0.0, r, PI - t, PI + t),
        arc(0.0, k, big, PI + t, TAU - t),
    ]
}

/// A 40 mm square about the origin with `holes` through it.
fn pierced(holes: Vec<Vec<(Curve2, f64, f64)>>, frame: Frame) -> ValidProfile {
    let c = [[-0.02, -0.02], [0.02, -0.02], [0.02, 0.02], [-0.02, 0.02]];
    let square = (0..4)
        .map(|i| {
            let ([ax, ay], [bx, by]) = (c[i], c[(i + 1) % 4]);
            let line = Line2::through(Point2::new(ax, ay), Point2::new(bx, by)).unwrap();
            (Curve2::Line2(line), 0.0, 0.04)
        })
        .collect();
    let mut key = 0;
    let mut segments = |curves: Vec<(Curve2, f64, f64)>| -> Vec<Segment> {
        curves
            .into_iter()
            .map(|(curve, t0, t1)| {
                key += 1;
                Segment {
                    key: SegmentKey(key),
                    curve,
                    t0,
                    t1,
                }
            })
            .collect()
    };
    let loops = [vec![square], holes]
        .concat()
        .into_iter()
        .enumerate()
        .map(|(i, c)| Loop {
            key: LoopKey(1000 + i as u128),
            segments: segments(c),
        })
        .collect();
    ValidProfile::new(Profile { frame, loops }).unwrap()
}

fn flat_frame() -> Frame {
    let (z, x) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    Frame::new(Point3::ORIGIN, z, x).unwrap()
}

/// Part `q` of a project: a plate `deep` millimetres thick with `holes`
/// through it, by way of a STEP file.
fn plate(holes: Vec<Vec<(Curve2, f64, f64)>>, deep: f64) -> (tempfile::TempDir, Session) {
    let up = Vector3::new(0.0, 0.0, 1.0);
    let profile = pierced(holes, flat_frame());
    let (body, _) = extrude(OpKey(1), &profile, up, 0.0, deep * 1e-3).unwrap();
    imported(body)
}

fn imported(body: Body) -> (tempfile::TempDir, Session) {
    let bytes = ryustep::write(
        &ryustep::WriteModel {
            products: vec![ryustep::Product {
                id: "q".into(),
                name: "q".into(),
                bodies: vec![body],
                ..Default::default()
            }],
        },
        &ryustep::WriteOptions::default(),
    )
    .unwrap();
    let (dir, mut s) = project();
    let file = dir.path().join("q.step");
    std::fs::write(&file, bytes).unwrap();
    must(
        &mut s,
        "import",
        json!({"path": file, "part": "q", "solid": true}),
    );
    (dir, s)
}

/// What is said of `s`'s part `q`: its verdict, whether some wall is
/// `cannot_say`, and how many places are counted.
fn said(s: &mut Session) -> (Value, bool, u64) {
    let h = explained(s, "q");
    let v = check(s, "q");
    (v["verdict"].clone(), !h.unsure.is_empty(), not_judged(&v))
}

/// The third review's bores: deep, and just off round.
#[test]
fn a_deep_bore_just_off_round_cant_be_said() {
    let at = [2.0, 1.0];
    for (name, hole) in [
        ("two 0.2 mm apart", drawn(&merged(1.5, 0.2), at, As::One)),
        (
            "the same, two faces",
            drawn(&merged(1.5, 0.2), at, As::Each),
        ),
        ("an oval", drawn(&lobed(1.5, 2, 0.05, 1), at, As::One)),
        ("three lobes", drawn(&lobed(1.5, 3, 0.05, 1), at, As::One)),
        (
            "an oval of halves",
            drawn(&lobed(1.5, 2, 0.05, 2), at, As::Each),
        ),
        (
            "an oval of four",
            drawn(&lobed(1.5, 2, 0.05, 4), at, As::Each),
        ),
        ("an oval of arcs", arcs(1.55, 1.45, at)),
    ] {
        let (_dir, mut s) = plate(vec![hole.clone()], 40.0);
        let (verdict, unsure, n) = said(&mut s);
        assert!(
            verdict == "cannot_say" && unsure && n > 0,
            "{name}: {verdict}"
        );
        // Slit through both sides, nothing goes round: it is counted.
        cut_q(&mut s);
        let (verdict, unsure, n) = said(&mut s);
        assert!(unsure || n > 0, "{name}, slit: {verdict}");
        // As shallow as lettering, it is counted too.
        let (_dir, mut s) = plate(vec![hole], 0.5);
        let (_, unsure, n) = said(&mut s);
        assert!(unsure || n > 0, "{name}, shallow");
    }
    // Far from round, it isn't a hole's; it is counted.
    let slot = drawn(&lobed(3.0, 2, 0.3, 1), at, As::One);
    let (_dir, mut s) = plate(vec![slot], 40.0);
    assert_eq!(said(&mut s), (json!("clear"), false, 1));
}

/// Slits part `q`'s bore at (2, 1) through both sides.
fn cut_q(s: &mut Session) {
    let target = s.project().part(&id("q")).unwrap().features.keys().next();
    let target = target.unwrap().to_string();
    must(
        s,
        "feature.add",
        json!({"part": "q", "type": "box", "id": "slit", "operation": "cut",
        "targets": [target], "params": {"x": 12, "y": 0.4, "z": 40},
        "placement": {"origin": [-4, 0.8, 0]}}),
    );
}

/// A bore that bends too little to see is a torus's wall; one that bends
/// as a drill can't isn't a hole.
#[test]
fn a_bore_that_hardly_bends_cant_be_said() {
    for (bend, turn, unsure) in [(2.0, 0.02, true), (0.06, 0.6, false)] {
        let round = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
        let hole = Curve2::Circle2(Circle2::new(round, 0.0015).unwrap());
        let profile = pierced(vec![vec![(hole, 0.0, TAU)]], flat_frame());
        let axis = Axis::new(Point3::new(bend, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)).unwrap();
        let (body, _) = revolve(OpKey(1), &profile, axis, 0.0, turn).unwrap();
        assert!(
            body.faces().any(|f| matches!(
                body.surface(body.face(f).unwrap().surface),
                Some(Surface::Torus(_))
            )),
            "no torus"
        );
        let (_dir, mut s) = imported(body);
        assert_eq!(said(&mut s).1, unsure, "{bend}");
    }
}

/// Seeded deep bores up to a tenth off round, however they are drawn, and
/// slit or not: a whole one can't be said, and none is let go unsaid.
#[test]
fn seeded_bores_off_round_are_never_passed_over() {
    let seeds = if cfg!(debug_assertions) { 24 } else { 200 };
    (0..seeds).into_par_iter().for_each(|case: u64| {
        let mut seed = 0x0ff_u64.wrapping_add(case.wrapping_mul(0x9e3779b97f4a7c15));
        let mut roll = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let r = 1.0 + roll(20) as f64 / 10.0;
        let off = (5 + roll(96)) as f64 / 1000.0;
        let at = [2.0, 1.0];
        let how = [As::One, As::Each][roll(2) as usize];
        let shape = roll(6);
        let pieces = if how == As::One {
            1
        } else {
            2 + roll(3) as u32
        };
        let hole = match shape {
            0 | 1 => drawn(&lobed(r, 2, off, pieces), at, how),
            2 | 3 => drawn(&lobed(r, 3 + roll(3) as u32, off, pieces), at, how),
            4 => drawn(&merged(r, 2.0 * r * off), at, how),
            _ => arcs(r * (1.0 + off), r * (1.0 - off), at),
        };
        let deep = 3.0 * r + roll(30) as f64;
        let (_dir, mut s) = plate(vec![hole], deep);
        let name = format!("case {case}: shape {shape} {how:?}, r {r}, off {off}, deep {deep}");
        let (verdict, unsure, n) = said(&mut s);
        assert!(unsure && verdict != "clear" && n > 0, "{name}: {verdict}");
        if roll(3) == 0 {
            cut_q(&mut s);
            let (verdict, unsure, n) = said(&mut s);
            assert!(unsure || n > 0, "{name}, slit: {verdict}");
        }
    });
}
