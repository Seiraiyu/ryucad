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
use ryukei::geom::{Surface, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::math;
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::topo::{Body, FaceId, Sense};
use ryumfg::{Holes, Passed};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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

fn check(s: &mut Session, part: &str) -> Value {
    must(s, "mfg.check", json!({"part": part, "process": "cnc"}))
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
    }
    h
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
        assert!(font.is_some() || raised || h.recesses > 0, "{h:?}");
        for r in v["rules"].as_array().unwrap() {
            let lines = r["not_judged"].as_array().map_or(0, Vec::len);
            assert_eq!(lines, usize::from(h.recesses > 0), "{r}");
        }
        assert_eq!(not_judged(&v), h.recesses as u64);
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

/// Imports each file and holds its parts to their explanations.
fn files(dir: &str, some: impl Fn(&str) -> bool) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(occt(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "stp"))
        .filter(|p| some(p.file_name().unwrap().to_str().unwrap()))
        .collect();
    all.sort();
    assert!(!all.is_empty());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|t| {
        let (all, next) = (&all, &next);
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
                        let h = explained(&mut s, &part);
                        let whole = h.unsure.iter().any(|u| u.whole);
                        solids += usize::from(!whole || !h.holes.is_empty());
                        let mut n = std::collections::BTreeMap::new();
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
}

#[test]
fn every_wall_of_the_files_occt_wrote_is_explained() {
    files("data/occt", |_| true);
}

/// NIST's machined test parts, committed with ryustep.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn every_wall_of_the_nist_parts_is_explained() {
    files("corpus", |_| true);
}
