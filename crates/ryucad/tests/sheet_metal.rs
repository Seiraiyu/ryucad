//! Sheet metal through the protocol (plan 16.A): plates and bent sections
//! from sketches against their closed forms; an edge flange against its
//! closed form; a tray of four flanges against the kernel's own call;
//! names kept across edits of every size, a hole on a flange following
//! them; refusals in the agent's terms. Every body passes the kernel's
//! checks, the self-intersection check among them; unfolds against
//! developed lengths, a slot cut across a bend line in the flat and
//! refolded, a partial unfold, names kept through unfold and refold, and a
//! closed tube's bend loop cleared by a rip (plan 16.B).

mod common;

use common::{call, must, project};
use ryucad::doc::id::Id;
use ryucad::error::Code;
use ryucad::proto::Request;
use ryucad::session::Session;
use serde_json::{Value, json};

fn add(s: &mut Session, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

/// What feature `f` leaves, in `inspect`.
fn body(s: &mut Session, f: &str) -> Value {
    must(s, "inspect", json!({"part": "p", "feature": f}))["bodies"][0].clone()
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

/// The reference to the edge of `solid` from `a` to `b` (mm).
fn edge(body: &Value, solid: &str, a: [f64; 3], b: [f64; 3]) -> String {
    let (a, b) = (vertex(body, a), vertex(body, b));
    let e = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .expect("an edge from a to b");
    format!("p/{solid}/{}", e["name"].as_str().unwrap())
}

/// Sketch `id` on `plane` of points `pts` (mm), fixed, joined in order by
/// lines, closed back to the first when `closed`.
fn chain(s: &mut Session, id: &str, plane: &str, pts: &[[f64; 2]], closed: bool) {
    add(s, json!({"type": "sketch", "id": id, "plane": plane}));
    let mut ops = Vec::new();
    for (i, at) in pts.iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    let n = if closed { pts.len() } else { pts.len() - 1 };
    for i in 0..n {
        ops.push(json!({"op": "add", "id": format!("l{}", i + 1), "type": "line",
                        "start": format!("p{}", i + 1), "end": format!("p{}", (i + 1) % pts.len() + 1)}));
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": id, "ops": ops}),
    );
}

/// Solid `solid` as feature `f` left it: checked, and its volume in mm³
/// certified (the true volume within `bound` of `value`).
fn certified(s: &mut Session, f: &str, solid: &str) -> ryukei::measure::Value {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r
        .features
        .iter()
        .find(|(i, _)| i.as_str() == f)
        .expect("listed");
    let out = out.as_ref().unwrap_or_else(|e| panic!("{f}: {e}"));
    let b = &out
        .solid(&Id::parse(solid, "feature").unwrap())
        .expect("the solid")
        .body;
    assert!(ryukei::check::check(b).is_empty(), "{f}");
    assert_eq!(ryukei::check::check_intersections(b), [], "{f}");
    ryukei::measure::mass(b, 1.0, &ryukei::measure::MassOptions::default())
        .unwrap()
        .volume
}

fn holds(v: ryukei::measure::Value, mm3: f64) {
    assert!(v.holds(mm3 * 1e-9, 1e-15), "{v:?} against {mm3} mm³");
}

/// A sheet's section area: `t` times its straight lengths, plus `t |φ|
/// (r + t / 2)` a corner.
fn section(t: f64, straight: f64, corners: &[(f64, f64)]) -> f64 {
    t * straight
        + corners
            .iter()
            .map(|(phi, r)| t * phi.abs() * (r + t / 2.0))
            .sum::<f64>()
}

const Q: f64 = core::f64::consts::FRAC_PI_2;

fn base(s: &mut Session, id: &str, sketch: &str, extra: Value) -> Value {
    let mut v = json!({"type": "base_flange", "id": id, "sketch": sketch, "thickness": "1.5 mm",
                       "radius": "1 mm", "allowance": {"k_factor": "0.44"}});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    add(s, v)
}

#[test]
fn a_plate_is_its_sketch_by_its_thickness() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    base(&mut s, "plate", "s", json!({}));
    holds(certified(&mut s, "plate", "plate"), 60.0 * 40.0 * 1.5);
}

#[test]
fn an_l_a_u_and_a_z_from_open_sketches() {
    let (_dir, mut s) = project();
    let (t, r, d) = (1.5, 1.0, 20.0);
    // L: the material on the walk's left; a right turn, away from it.
    chain(
        &mut s,
        "l",
        "xy",
        &[[40.0, 0.0], [0.0, 0.0], [0.0, 30.0]],
        false,
    );
    base(&mut s, "bl", "l", json!({"depth": "20 mm"}));
    holds(
        certified(&mut s, "bl", "bl"),
        d * section(t, (40.0 - r) + (30.0 - r), &[(Q, r)]),
    );
    // U, 100 mm along x: two left turns, towards it.
    chain(
        &mut s,
        "u",
        "xy",
        &[[100.0, 30.0], [100.0, 0.0], [140.0, 0.0], [140.0, 30.0]],
        false,
    );
    base(&mut s, "bu", "u", json!({"depth": "20 mm"}));
    let lose = r + t;
    let straight = (30.0 - lose) + (40.0 - 2.0 * lose) + (30.0 - lose);
    holds(
        certified(&mut s, "bu", "bu"),
        d * section(t, straight, &[(Q, r), (Q, r)]),
    );
    // Z, 200 mm along x: one each way.
    chain(
        &mut s,
        "z",
        "xy",
        &[[200.0, 0.0], [220.0, 0.0], [220.0, 25.0], [245.0, 25.0]],
        false,
    );
    base(&mut s, "bz", "z", json!({"depth": "20 mm"}));
    let straight = (20.0 - lose) + (25.0 - r - lose) + (25.0 - r);
    holds(
        certified(&mut s, "bz", "bz"),
        d * section(t, straight, &[(Q, r), (-Q, r)]),
    );
    // Reversed, the L's material is on the right: the corner turns towards
    // it, both lines losing r + t.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "bl", "reverse": true}),
    );
    holds(
        certified(&mut s, "bl", "bl"),
        d * section(t, (40.0 - lose) + (30.0 - lose), &[(Q, r)]),
    );
}

/// A plate `plate` 60 × 40 × 1.5 mm and its right top edge (x = 60,
/// z = 1.5) with its far corner (y = 40).
fn plated() -> (tempfile::TempDir, Session, String, String) {
    let (dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    base(&mut s, "plate", "s", json!({}));
    let b = body(&mut s, "plate");
    let rim = edge(&b, "plate", [60.0, 0.0, 1.5], [60.0, 40.0, 1.5]);
    let corner = format!("p/plate/{}", vertex(&b, [60.0, 40.0, 1.5]));
    (dir, s, rim, corner)
}

#[test]
fn an_edge_flange_makes_an_l_of_its_closed_form() {
    let (_dir, mut s, rim, _) = plated();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    let (w, a, t, r, l) = (40.0, 60.0, 1.5, 1.0, 20.0);
    let want = w * t * (a - (r + t))
        + w * core::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r)
        + w * t * (l - (r + t));
    holds(certified(&mut s, "f", "plate"), want);
    // Measured from the bend's end, the flange's straight length is the
    // length itself.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "measured": "tangent"}),
    );
    let want = w * t * (a - (r + t))
        + w * core::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r)
        + w * t * l;
    holds(certified(&mut s, "f", "plate"), want);
}

#[test]
fn a_tray_of_four_flanges_is_the_kernels_own() {
    // Four flanges round the plate, set back 5 mm with rectangular reliefs
    // from the founder, one corner set back 8 mm: the body is bit for bit
    // what the kernel's own call makes with the same edges, ends mapped
    // by hand from each edge's direction.
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    base(
        &mut s,
        "plate",
        "s",
        json!({"relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}),
    );
    let b = body(&mut s, "plate");
    let z = 1.5;
    let corners = [
        [0.0, 0.0, z],
        [60.0, 0.0, z],
        [60.0, 40.0, z],
        [0.0, 40.0, z],
    ];
    let rims: Vec<String> = (0..4)
        .map(|i| edge(&b, "plate", corners[i], corners[(i + 1) % 4]))
        .collect();
    let far = format!("p/plate/{}", vertex(&b, corners[2]));
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": rims, "angle": "90 deg",
                       "length": "15 mm", "setback": "5 mm",
                       "ends": [{"vertex": far, "setback": "8 mm"}]}),
    );
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap().clone();
    let plate = Id::parse("plate", "feature").unwrap();
    let ours = r
        .output(&Id::parse("f", "feature").unwrap())
        .unwrap()
        .solid(&plate)
        .unwrap()
        .body
        .clone();
    let base_body = r
        .output(&plate)
        .unwrap()
        .solid(&plate)
        .unwrap()
        .body
        .clone();
    // The kernel's own call.
    use ryukei::sheet_metal::{EdgeFlange, FlangePosition, Measure, Relief};
    let name = |t: &str| ryucad::doc::reference::parse_name(t.rsplit('/').next().unwrap()).unwrap();
    let far_name = name(&far);
    let flanges: Vec<EdgeFlange> = rims
        .iter()
        .map(|e| {
            let n = name(e);
            let eid = match base_body.by_name(n) {
                Some(ryukei::topo::EntityId::Edge(e)) => e,
                _ => unreachable!(),
            };
            let x = base_body.edge(eid).unwrap();
            let ends = [
                base_body.vertex(x.start).unwrap().name,
                base_body.vertex(x.end).unwrap().name,
            ];
            let setbacks = ends.map(|v| if v == far_name { 8e-3 } else { 5e-3 });
            EdgeFlange {
                edge: n,
                side: None,
                angle: Q,
                length: 15e-3,
                measured: Measure::OuterMould,
                radius: 1e-3,
                position: FlangePosition::MaterialInside,
                setbacks,
                reliefs: [Relief::Rectangular {
                    width: 1e-3,
                    depth: 5e-4,
                }; 2],
            }
        })
        .collect();
    let key = ryucad::rebuild::op_key(&part, &Id::parse("f", "feature").unwrap());
    let (theirs, _) =
        ryukei::sheet_metal::flange(key, &base_body, &flanges, &Default::default()).unwrap();
    assert_eq!(ours.dump(), theirs.dump());
    assert_eq!(ryukei::check::check_intersections(&ours), []);
    let model = ryukei::sheet_metal::recognize(&ours, &Default::default()).unwrap();
    assert_eq!(model.bends.len(), 4);
}

#[test]
fn names_last_across_every_size_and_a_hole_on_a_flange_follows() {
    let (_dir, mut s, rim, _) = plated();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    // The flange's outer side: a plane facing +x, a face of the flange.
    let b = body(&mut s, "f");
    let outer = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["origin"]["part"] == "flange"
                && f["surface"]["type"] == "plane"
                && (f["surface"]["frame"]["z"][0].as_f64().unwrap()
                    * if f["reversed"] == true { -1.0 } else { 1.0 })
                    == 1.0
        })
        .map(|f| format!("p/plate/{}", f["name"].as_str().unwrap()))
        .expect("the flange's outer side");
    // A 3 mm hole through it, from a sketch on that face.
    add(&mut s, json!({"type": "sketch", "id": "hs", "face": outer}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "hs", "ops": [
        {"op": "add", "id": "c", "type": "point", "at": [0, 0]},
        {"op": "add", "id": "ci", "type": "circle", "center": "c", "r": 1.5}]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "hole", "sketch": "hs", "operation": "cut",
                       "targets": ["plate"], "extent": {"type": "through_all", "both": true}}),
    );
    let names = |s: &mut Session| -> std::collections::BTreeSet<String> {
        body(s, "f")["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let first = names(&mut s);
    for (id, edit) in [
        ("f", json!({"angle": "80 deg"})),
        ("f", json!({"length": "25 mm"})),
        ("plate", json!({"radius": "2 mm"})),
        ("plate", json!({"thickness": "1.2 mm"})),
        ("plate", json!({"allowance": {"k_factor": "0.4"}})),
    ] {
        let mut e = edit.clone();
        e["part"] = json!("p");
        e["id"] = json!(id);
        must(&mut s, "feature.edit", e);
        assert_eq!(names(&mut s), first, "{id}: {edit}");
        // The hole still cuts: the part rebuilds with nothing failing.
        let part = Id::parse("p", "part").unwrap();
        let r = s.rebuilt(&part).unwrap();
        assert_eq!(r.failed(), 0, "{edit}: {:?}", r.features);
    }
}

#[test]
fn refusals_are_in_the_agents_terms() {
    let (_dir, mut s, rim, corner) = plated();
    let failed = |s: &mut Session, f: &str| -> Value {
        let part = Id::parse("p", "part").unwrap();
        let r = s.rebuilt(&part).unwrap();
        let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == f).unwrap();
        let e = out.as_ref().unwrap_err();
        json!({"code": e.code, "details": e.details})
    };
    // A setback with no relief cuts into the base.
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim.clone()], "angle": "90 deg",
                       "length": "20 mm", "ends": [{"vertex": corner.clone(), "setback": "5 mm"}]}),
    );
    let e = failed(&mut s, "f");
    assert_eq!(
        (e["code"].as_str(), e["details"]["reason"].as_str()),
        (Some("sheet_metal_failed"), Some("relief_needed")),
        "{e}"
    );
    assert!(
        e["details"]["hint"]
            .as_str()
            .unwrap()
            .contains("--end-relief"),
        "{e}"
    );
    must(&mut s, "feature.delete", json!({"part": "p", "id": "f"}));
    // Two flanges meeting at a corner, not set back.
    let b = body(&mut s, "plate");
    let near = edge(&b, "plate", [60.0, 40.0, 1.5], [0.0, 40.0, 1.5]);
    add(
        &mut s,
        json!({"type": "flange", "id": "g", "edges": [rim.clone(), near], "angle": "90 deg",
                       "length": "20 mm"}),
    );
    let e = failed(&mut s, "g");
    assert_eq!(e["details"]["reason"], "flanges_meet", "{e}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "g"}));
    // An edge between two walls.
    let up = edge(&b, "plate", [60.0, 0.0, 0.0], [60.0, 0.0, 1.5]);
    add(
        &mut s,
        json!({"type": "flange", "id": "h", "edges": [up], "angle": "90 deg", "length": "20 mm"}),
    );
    let e = failed(&mut s, "h");
    assert_eq!(e["details"]["reason"], "not_a_flange_edge", "{e}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "h"}));
    // A block with a boss isn't sheet metal: its flange says so, naming the
    // face that stands out of the sheet.
    add(
        &mut s,
        json!({"type": "box", "id": "blk", "params": {"x": 40, "y": 30, "z": 2},
                       "placement": {"origin": [0, 100, 0]}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "boss", "params": {"radius": 3, "height": 10},
                       "placement": {"origin": [20, 115, 0]}, "operation": "join", "targets": ["blk"]}),
    );
    let k = body(&mut s, "boss");
    let top = edge(&k, "blk", [40.0, 100.0, 2.0], [40.0, 130.0, 2.0]);
    add(
        &mut s,
        json!({"type": "flange", "id": "i", "target": "blk", "edges": [top], "angle": "90 deg",
                       "length": "10 mm", "radius": "1 mm"}),
    );
    let e = failed(&mut s, "i");
    assert_eq!(e["details"]["reason"], "out_of_slab", "{e}");
    assert!(e["details"]["entities"][0]["reference"].is_string(), "{e}");
}

#[test]
fn the_sheet_report_gives_the_thickness_and_bend_table() {
    let (_dir, mut s, rim, _) = plated();
    // A plate: its thickness, no bends.
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    assert_eq!(
        (
            v["schema"].as_u64(),
            v["solid"].as_str(),
            v["state"].as_str()
        ),
        (Some(1), Some("plate"), Some("folded")),
        "{v}"
    );
    assert!(
        (v["thickness_m"].as_f64().unwrap() - 1.5e-3).abs() < 1e-12,
        "{v}"
    );
    assert_eq!(v["bends"], json!([]));
    assert_eq!(v["tree"], true);
    // A flange: one bend, its developed length θ (r + k t).
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    let b = &v["bends"][0];
    assert!(
        (b["radius_m"].as_f64().unwrap() - 1e-3).abs() < 1e-12,
        "{v}"
    );
    assert!(
        (b["angle_deg"].as_f64().unwrap() - 90.0).abs() < 1e-9,
        "{v}"
    );
    let want = Q * (1e-3 + 0.44 * 1.5e-3);
    assert!(
        (b["developed_m"].as_f64().unwrap() - want).abs() < 1e-12,
        "{v}"
    );
    assert_eq!(v["allowance_from"], "plate");
    // Its bend face resolves as any face does.
    let r = b["bend"].as_str().unwrap();
    must(&mut s, "measure", json!({"entities": [r]}));
    // By a deduction: 2 (r + t) tan(θ / 2) - bd.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "plate", "allowance": {"deduction": "2.4 mm"}}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    let want = 2.0 * (1e-3 + 1.5e-3) - 2.4e-3;
    assert!(
        (v["bends"][0]["developed_m"].as_f64().unwrap() - want).abs() < 1e-12,
        "{v}"
    );
}

#[test]
fn the_sheet_report_refuses_what_isnt_sheet_metal() {
    let (_dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "box", "id": "blk", "params": {"x": 40, "y": 30, "z": 2}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "boss", "params": {"radius": 3, "height": 10},
                       "placement": {"origin": [20, 15, 0]}, "operation": "join", "targets": ["blk"]}),
    );
    let e = call(&mut s, "sheet.get", json!({"part": "p"})).unwrap_err();
    assert_eq!(e.code, Code::SheetMetalFailed, "{e}");
    // Two solids and none named.
    // A thin box, so recognition reads it as a plate (a cube's edges are
    // sharp bends).
    add(
        &mut s,
        json!({"type": "box", "id": "other", "params": {"x": 10, "y": 10, "z": 1},
                       "placement": {"origin": [100, 0, 0]}}),
    );
    let e = call(&mut s, "sheet.get", json!({"part": "p"})).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam, "{e}");
    // A plain box is a plate as far as recognition goes: no base flange
    // gives it an allowance.
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "other"}));
    assert_eq!(v["allowance"], Value::Null, "{v}");
}

/// Unfold `id` of `target` with `extra`'s fields.
fn unfold(s: &mut Session, id: &str, target: &str, extra: Value) -> Value {
    let mut v = json!({"type": "unfold", "id": id, "target": target});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    add(s, v)
}

fn same(a: ryukei::measure::Value, b: ryukei::measure::Value) {
    assert!(
        (a.value() - b.value()).abs() <= a.bound() + b.bound() + 1e-15,
        "{a:?} against {b:?}"
    );
}

#[test]
fn an_l_a_u_and_a_z_unfold_to_their_developed_lengths() {
    let (_dir, mut s) = project();
    let (t, r, d, k) = (1.5, 1.0, 20.0, 0.44);
    let ba = |phi: f64| phi.abs() * (r + k * t);
    let lose = r + t;
    for (sk, base_id, pts, straight, corners) in [
        (
            "l",
            "bl",
            vec![[40.0, 0.0], [0.0, 0.0], [0.0, 30.0]],
            (40.0 - r) + (30.0 - r),
            vec![Q],
        ),
        (
            "u",
            "bu",
            vec![[100.0, 30.0], [100.0, 0.0], [140.0, 0.0], [140.0, 30.0]],
            (30.0 - lose) + (40.0 - 2.0 * lose) + (30.0 - lose),
            vec![Q, Q],
        ),
        (
            "z",
            "bz",
            vec![[200.0, 0.0], [220.0, 0.0], [220.0, 25.0], [245.0, 25.0]],
            (20.0 - lose) + (25.0 - r - lose) + (25.0 - r),
            vec![Q, -Q],
        ),
    ] {
        chain(&mut s, sk, "xy", &pts, false);
        base(&mut s, base_id, sk, json!({"depth": "20 mm"}));
        let u = format!("u_{base_id}");
        unfold(&mut s, &u, base_id, json!({}));
        let flat_len = straight + corners.iter().map(|p| ba(*p)).sum::<f64>();
        holds(certified(&mut s, &u, base_id), d * t * flat_len);
        let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": base_id}));
        assert_eq!(v["state"], "flat", "{v}");
    }
}

#[test]
fn a_deduction_unfolds_as_the_k_factor_it_equals() {
    let (_dir, mut s, rim, _) = plated();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    let (r, t, k) = (1e-3, 1.5e-3, 0.44);
    // bd = 2 (r + t) tan(θ / 2) - θ (r + k t), at θ = 90°.
    let bd = 2.0 * (r + t) - Q * (r + k * t);
    unfold(&mut s, "uk", "plate", json!({}));
    let by_k = certified(&mut s, "uk", "plate");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "uk"}));
    unfold(
        &mut s,
        "ud",
        "plate",
        json!({"allowance": {"deduction": format!("{} mm", bd * 1e3)}}),
    );
    same(certified(&mut s, "ud", "plate"), by_k);
}

#[test]
fn a_tray_unfolds_to_its_plate_and_strips_keeping_its_volume() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    base(
        &mut s,
        "plate",
        "s",
        json!({"allowance": {"k_factor": "0.5"},
        "relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}),
    );
    let b = body(&mut s, "plate");
    let z = 1.5;
    let corners = [
        [0.0, 0.0, z],
        [60.0, 0.0, z],
        [60.0, 40.0, z],
        [0.0, 40.0, z],
    ];
    let rims: Vec<String> = (0..4)
        .map(|i| edge(&b, "plate", corners[i], corners[(i + 1) % 4]))
        .collect();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": rims, "angle": "90 deg",
                       "length": "15 mm", "setback": "5 mm"}),
    );
    unfold(&mut s, "u", "plate", json!({}));
    same(
        certified(&mut s, "u", "plate"),
        certified(&mut s, "f", "plate"),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    assert_eq!(
        (v["state"].as_str(), v["unfolded"].as_array().map(Vec::len)),
        (Some("flat"), Some(4)),
        "{v}"
    );
    // Four bend lines, every one in the rebuild report.
    let rb = must(&mut s, "rebuild", json!({"part": "p"}));
    let u = rb["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "u")
        .unwrap()
        .clone();
    assert_eq!(u["flat"]["bends"], 4, "{u}");
}

/// The plated plate flanged on its right edge and unfolded about its top
/// at a K-factor of a half; the plate's top face as a reference.
fn unfolded() -> (tempfile::TempDir, Session) {
    let (dir, mut s, rim, _) = plated();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    // The plate's top: the side whose faces the plate's base flange made
    // and which lies at z = 1.5 mm.
    let b = body(&mut s, "f");
    let top = v["flanges"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| f["sides"].as_array().unwrap().clone())
        .flat_map(|side| side.as_array().unwrap().clone())
        .map(|f| f.as_str().unwrap().to_owned())
        .find(|f| {
            let n = f.rsplit('/').next().unwrap();
            b["faces"].as_array().unwrap().iter().any(|x| {
                x["name"] == n
                    && x["origin"]["feature"] == "plate"
                    && x["surface"]["type"] == "plane"
                    && (x["surface"]["frame"]["origin"][2].as_f64().unwrap() - 1.5e-3).abs() < 1e-12
            })
        })
        .expect("the plate's top");
    unfold(
        &mut s,
        "u",
        "plate",
        json!({"fixed_face": top, "allowance": {"k_factor": "0.5"}}),
    );
    (dir, s)
}

#[test]
fn a_slot_across_a_bend_line_in_the_flat_refolds_checked_clean() {
    let (_dir, mut s) = unfolded();
    // The strip runs from x = 57.5 for θ (r + t / 2): a 4 × 4 mm slot
    // across its middle crosses both bend lines.
    let ba = Q * 1.75;
    let mid = 57.5 + ba / 2.0;
    chain(
        &mut s,
        "slot_s",
        "xy",
        &[
            [mid - 2.0, 18.0],
            [mid + 2.0, 18.0],
            [mid + 2.0, 22.0],
            [mid - 2.0, 22.0],
        ],
        true,
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "slot", "sketch": "slot_s", "operation": "cut",
                       "targets": ["plate"], "extent": {"type": "through_all", "both": true}}),
    );
    let flat = certified(&mut s, "u", "plate");
    let cut = certified(&mut s, "slot", "plate");
    holds(cut, flat.value() * 1e9 - 4.0 * 4.0 * 1.5);
    add(
        &mut s,
        json!({"type": "refold", "id": "rf", "target": "plate", "unfold": "u"}),
    );
    // Checked clean (`certified` checks), with the cut flat's volume.
    same(certified(&mut s, "rf", "plate"), cut);
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    assert_eq!(
        (v["state"].as_str(), v["bends"].as_array().map(Vec::len)),
        (Some("folded"), Some(1)),
        "{v}"
    );
    // The cut in the flat split the slot's walls at the bend lines, so
    // the refold kept every name the cut made, origins and all.
    let names = |s: &mut Session, f: &str| -> std::collections::BTreeSet<String> {
        body(s, f)["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(&mut s, "rf"), names(&mut s, "slot"));
}

#[test]
fn names_last_through_unfold_and_refold_across_edits() {
    let (_dir, mut s) = unfolded();
    add(
        &mut s,
        json!({"type": "refold", "id": "rf", "target": "plate", "unfold": "u"}),
    );
    let names = |s: &mut Session, f: &str| -> std::collections::BTreeSet<String> {
        body(s, f)["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let folded = names(&mut s, "f");
    assert_eq!(names(&mut s, "u"), folded);
    assert_eq!(names(&mut s, "rf"), folded);
    for (id, edit) in [
        ("f", json!({"angle": "80 deg"})),
        ("f", json!({"length": "25 mm"})),
        ("plate", json!({"radius": "2 mm"})),
        ("plate", json!({"thickness": "1.2 mm"})),
        ("u", json!({"allowance": {"k_factor": "0.4"}})),
    ] {
        let mut e = edit.clone();
        e["part"] = json!("p");
        e["id"] = json!(id);
        must(&mut s, "feature.edit", e);
        let now = names(&mut s, "f");
        assert_eq!(names(&mut s, "u"), now, "{id}: {edit}");
        assert_eq!(names(&mut s, "rf"), now, "{id}: {edit}");
        assert_eq!(now, folded, "{id}: {edit}");
    }
}

#[test]
fn a_partial_unfold_leaves_the_rest_folded() {
    let (_dir, mut s, rim, _) = plated();
    let b = body(&mut s, "plate");
    let left = edge(&b, "plate", [0.0, 0.0, 1.5], [0.0, 40.0, 1.5]);
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim, left], "angle": "90 deg",
                       "length": "20 mm"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    let first = v["bends"][0]["bend"].as_str().unwrap().to_owned();
    unfold(&mut s, "u", "plate", json!({"only": [first]}));
    let v = must(&mut s, "sheet.get", json!({"part": "p"}));
    assert_eq!(
        (v["state"].as_str(), v["bends"].as_array().map(Vec::len)),
        (Some("partly"), Some(1)),
        "{v}"
    );
    // A partial unfold keeps the volume at a K-factor of a half too.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "plate", "allowance": {"k_factor": "0.5"}}),
    );
    same(
        certified(&mut s, "u", "plate"),
        certified(&mut s, "f", "plate"),
    );
}

/// Sketch `id` on xy: a square ring `side` mm across with its outer
/// corners rounded at `r + t` and its inner at `r`, about the same
/// centres, so it extrudes to a closed tube of four bends.
fn ring(s: &mut Session, id: &str, side: f64, r: f64, t: f64) {
    add(s, json!({"type": "sketch", "id": id, "plane": "xy"}));
    let ro = r + t;
    let c = [
        [ro, ro],
        [side - ro, ro],
        [side - ro, side - ro],
        [ro, side - ro],
    ];
    let mut ops = Vec::new();
    // Only the centres are fixed: fixing an arc's ends as well makes its
    // end's place on its circle redundant.
    let point = |ops: &mut Vec<Value>, name: String, at: [f64; 2]| {
        ops.push(json!({"op": "add", "id": name, "type": "point", "at": at}));
    };
    for (k, cc) in c.iter().enumerate() {
        point(&mut ops, format!("k{k}"), *cc);
        ops.push(json!({"op": "add", "type": "fix", "a": format!("k{k}")}));
    }
    // Each loop counterclockwise: side k runs from corner k to corner k+1,
    // `out_of[k]` from them, then the arc about corner k+1 turns a quarter
    // to the next side.
    let out_of = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
    for (tag, rad) in [("o", ro), ("i", r)] {
        for k in 0..4 {
            let n = (k + 1) % 4;
            let a = [c[k][0] + out_of[k][0] * rad, c[k][1] + out_of[k][1] * rad];
            let b = [c[n][0] + out_of[k][0] * rad, c[n][1] + out_of[k][1] * rad];
            point(&mut ops, format!("{tag}a{k}"), a);
            point(&mut ops, format!("{tag}b{k}"), b);
        }
        for k in 0..4 {
            let n = (k + 1) % 4;
            ops.push(
                json!({"op": "add", "id": format!("{tag}l{k}"), "type": "line",
                            "start": format!("{tag}a{k}"), "end": format!("{tag}b{k}")}),
            );
            ops.push(
                json!({"op": "add", "id": format!("{tag}r{k}"), "type": "arc",
                            "center": format!("k{n}"), "start": format!("{tag}b{k}"),
                            "end": format!("{tag}a{n}")}),
            );
        }
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": id, "ops": ops}),
    );
}

#[test]
fn a_closed_tube_is_a_bend_loop_until_a_rip_opens_it() {
    let (_dir, mut s) = project();
    ring(&mut s, "r", 40.0, 1.0, 1.5);
    add(
        &mut s,
        json!({"type": "extrude", "id": "tube", "sketch": "r",
                       "extent": {"type": "blind", "length": "20 mm"}}),
    );
    // No base flange founded it: an unfold gives its allowance.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "unfold", "id": "u", "target": "tube"}),
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.details["pointer"].as_str()),
        (Code::InvalidParam, Some("/allowance")),
        "{e}"
    );
    // A loop: refused, its hint to rip it. (A write that recognizes the
    // tube already refuses it so: either way, the same refusal.)
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "unfold", "id": "u",
        "target": "tube", "allowance": {"k_factor": "0.5"}}),
    );
    let e = match e {
        Err(e) => e,
        Ok(_) => {
            let part = Id::parse("p", "part").unwrap();
            let r = s.rebuilt(&part).unwrap();
            r.features
                .iter()
                .find(|(i, _)| i.as_str() == "u")
                .unwrap()
                .1
                .clone()
                .unwrap_err()
        }
    };
    assert_eq!(
        (e.code, e.details["reason"].as_str()),
        (Code::SheetMetalFailed, Some("bend_loop")),
        "{e}"
    );
    assert!(e.details["hint"].as_str().unwrap().contains("rip"), "{e}");
    let _ = call(&mut s, "feature.delete", json!({"part": "p", "id": "u"}));
    // A rip: a 0.5 mm slit through the bottom wall, the whole depth.
    add(
        &mut s,
        json!({"type": "box", "id": "rip", "params": {"x": 0.5, "y": 3, "z": 30},
                       "placement": {"origin": [19.75, -0.5, -5]},
                       "operation": "cut", "targets": ["tube"]}),
    );
    unfold(
        &mut s,
        "u",
        "tube",
        json!({"allowance": {"k_factor": "0.5"}}),
    );
    same(
        certified(&mut s, "u", "tube"),
        certified(&mut s, "rip", "tube"),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "tube"}));
    assert_eq!(v["state"], "flat", "{v}");
}

use ryucad::sheet_metal::flat::{self, From, Options};

/// The L of `an_l_a_u_and_a_z_from_open_sketches`, 20 mm deep, at a
/// K-factor of 0.44: runs of 39 and 29 mm and a quarter turn of 1 mm
/// inside, 1.5 mm thick.
fn l_part() -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    chain(
        &mut s,
        "l",
        "xy",
        &[[40.0, 0.0], [0.0, 0.0], [0.0, 30.0]],
        false,
    );
    base(&mut s, "bl", "l", json!({"depth": "20 mm"}));
    (dir, s)
}

/// The L's flat length in mm: its runs and its bend's developed length.
fn l_flat_mm(k: f64) -> f64 {
    let (t, r) = (1.5, 1.0);
    (40.0 - r) + (30.0 - r) + Q * (r + k * t)
}

fn outline_mm2(f: &flat::FlatOf) -> f64 {
    f.pattern
        .loops
        .iter()
        .filter(|l| l.outer)
        .map(|l| l.area())
        .sum::<f64>()
        * 1e6
}

#[test]
fn a_folded_solid_is_unfolded_whole_in_memory() {
    let (_dir, mut s) = l_part();
    let f = flat::of(&mut s, "p", None, None, &Options::default())
        .unwrap()
        .1;
    assert_eq!(f.solid.as_str(), "bl");
    assert_eq!(f.from, From::Whole);
    assert!(
        (outline_mm2(&f) - 20.0 * l_flat_mm(0.44)).abs() < 1e-6,
        "{}",
        outline_mm2(&f)
    );
    assert_eq!(f.pattern.bend_lines.len(), 1);
    // The bend named as sheet.get names it.
    let sheet = must(&mut s, "sheet.get", json!({"part": "p"}));
    assert_eq!(f.bends[0], sheet["bends"][0]["bend"].as_str().unwrap());
    // Asked again: the same, from the session's cache.
    let again = flat::of(&mut s, "p", None, None, &Options::default())
        .unwrap()
        .1;
    assert!(std::sync::Arc::ptr_eq(&f, &again));
    // An override: the bend at a K-factor of a half.
    let o = Options {
        fixed: None,
        bends: vec![json!({"bend": f.bends[0], "k_factor": "0.5"})],
    };
    let half = flat::of(&mut s, "p", None, None, &o).unwrap().1;
    assert!((outline_mm2(&half) - 20.0 * l_flat_mm(0.5)).abs() < 1e-6);
}

#[test]
fn a_flat_in_force_is_redrawn_with_its_cuts() {
    let (_dir, mut s) = l_part();
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "unfold", "id": "u", "target": "bl"}),
    );
    // A 4 mm hole through the flat's first run, 10 mm from its end.
    let u = flat::of(&mut s, "p", None, None, &Options::default())
        .unwrap()
        .1;
    assert_eq!(u.from, From::Unfold(Id::parse("u", "feature").unwrap()));
    let before = outline_mm2(&u);
    let holes = |f: &flat::FlatOf| f.pattern.loops.iter().filter(|l| !l.outer).count();
    assert_eq!(holes(&u), 0);
    // The flat lies in y = -1.5 mm, so the hole is sketched on zx (normal
    // y), at x = 30 mm, z = 10 mm.
    add(&mut s, json!({"type": "sketch", "id": "h", "plane": "zx"}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "h", "ops": [
        {"op": "add", "id": "p1", "type": "point", "at": [10.0, 30.0]},
        {"op": "add", "type": "fix", "a": "p1"}]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "d", "sketch": "h", "diameter": "4 mm",
                       "depth": "through_all", "targets": ["bl"]}),
    );
    let cut = flat::of(&mut s, "p", None, None, &Options::default())
        .unwrap()
        .1;
    assert_eq!(holes(&cut), 1);
    assert_eq!(cut.pattern.bend_lines, u.pattern.bend_lines);
    assert!((outline_mm2(&cut) - before).abs() < 1e-9);
    // The unfold's own made this flat: no fixed face, no overrides.
    let o = Options {
        fixed: Some(format!("p/bl/{}", u.bends[0].rsplit('/').next().unwrap())),
        bends: vec![],
    };
    let e = flat::of(&mut s, "p", None, None, &o).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam, "{e}");
}

#[test]
fn a_flat_says_what_it_cant_take() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "b",
        "xy",
        &[[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [0.0, 20.0]],
        true,
    );
    // A block made by an extrude: no base flange, no allowance.
    add(
        &mut s,
        json!({"type": "extrude", "id": "x", "sketch": "b", "extent": {"type": "blind", "length": "2 mm"}}),
    );
    let f = flat::of(&mut s, "p", None, None, &Options::default());
    // A plate: no bends, so nothing wants an allowance; its outline alone.
    let f = f.unwrap().1;
    assert!(f.pattern.bend_lines.is_empty());
    assert!((outline_mm2(&f) - 600.0).abs() < 1e-6);
    let (_dir, mut s) = l_part();
    let e = flat::of(&mut s, "p", Some("nope"), None, &Options::default()).unwrap_err();
    assert_eq!(e.code, Code::NotFound);
    let o = Options {
        fixed: None,
        bends: vec![json!({"bend": "p/bl/00000000000000000000000000000001", "k_factor": "0.5"})],
    };
    let e = flat::of(&mut s, "p", None, None, &o).unwrap_err();
    assert_eq!(
        (e.code, e.details["pointer"].as_str()),
        (Code::InvalidParam, Some("/bends/0/bend"))
    );
}

#[test]
fn flat_get_answers_the_pattern_in_millimetres() {
    let (_dir, mut s) = l_part();
    let v = must(&mut s, "flat.get", json!({"part": "p"}));
    assert_eq!(
        (
            v["schema"].as_i64(),
            v["solid"].as_str(),
            v["from"].as_str()
        ),
        (Some(1), Some("bl"), Some("whole"))
    );
    assert_eq!(v["thickness_m"], 0.0015);
    let loops = v["loops"].as_array().unwrap();
    let outline: f64 = loops
        .iter()
        .filter(|l| l["outer"] == true)
        .map(|l| l["area_mm2"].as_f64().unwrap())
        .sum();
    assert!((outline - 20.0 * l_flat_mm(0.44)).abs() < 1e-6);
    for seg in loops.iter().flat_map(|l| l["segments"].as_array().unwrap()) {
        assert!(seg["edge"].as_str().unwrap().starts_with("p/bl/"), "{seg}");
        assert!(
            ["line", "arc", "circle", "ellipse", "spline"].contains(&seg["kind"].as_str().unwrap())
        );
        assert!(seg["polyline_mm"].as_array().unwrap().len() >= 2);
    }
    let b = &v["bend_lines"][0];
    let sheet = must(&mut s, "sheet.get", json!({"part": "p"}));
    assert_eq!(b["bend"], sheet["bends"][0]["bend"]);
    assert_eq!(
        b["note"],
        "UP 90° R1 K0.44".replace(
            "UP",
            b["direction"].as_str().unwrap().to_uppercase().as_str()
        )
    );
    assert!((b["developed_mm"].as_f64().unwrap() - Q * (1.0 + 0.44 * 1.5)).abs() < 1e-9);
    // An override by text, as the CLI sends it.
    let half = must(
        &mut s,
        "flat.get",
        json!({"part": "p", "bends": [{"bend": b["bend"], "k_factor": "0.5"}]}),
    );
    assert!(
        half["bend_lines"][0]["note"]
            .as_str()
            .unwrap()
            .ends_with("K0.5")
    );
}

/// The flat, its DXF and an override follow a parameter their allowance
/// reads: the folded body's hash doesn't move with it, so the session's
/// flats are keyed by the allowance's value, not its text.
#[test]
fn a_flat_follows_the_parameter_its_allowance_reads() {
    let (_dir, mut s) = project();
    must(
        &mut s,
        "param.set",
        json!({"part": "p", "parameters": {"kf": "0.44"}}),
    );
    chain(
        &mut s,
        "l",
        "xy",
        &[[40.0, 0.0], [0.0, 0.0], [0.0, 30.0]],
        false,
    );
    base(
        &mut s,
        "bl",
        "l",
        json!({"depth": "20 mm", "allowance": {"k_factor": "kf"}}),
    );
    let note = |s: &mut Session, bends: Value| {
        let v = must(s, "flat.get", json!({"part": "p", "bends": bends}));
        let outline: f64 = v["loops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["outer"] == true)
            .map(|l| l["area_mm2"].as_f64().unwrap())
            .sum();
        let b = &v["bend_lines"][0];
        (
            b["note"].as_str().unwrap().to_owned(),
            outline,
            b["bend"].clone(),
        )
    };
    let dxf = |s: &mut Session| {
        let req = Request::from_rpc("export", Some(json!({"part": "p", "format": "dxf"}))).unwrap();
        ryucad::server::answer_live(s, None, None, req)
            .unwrap()
            .binary
            .unwrap()
    };
    let (before, area, bend) = note(&mut s, json!([]));
    assert!(before.ends_with("K0.44"), "{before}");
    assert!((area - 20.0 * l_flat_mm(0.44)).abs() < 1e-6);
    let dxf_before = dxf(&mut s);
    let over = json!([{"bend": bend, "k_factor": "kf"}]);
    assert!(note(&mut s, over.clone()).0.ends_with("K0.44"));
    must(
        &mut s,
        "param.set",
        json!({"part": "p", "parameters": {"kf": "0.2"}}),
    );
    let (after, area, _) = note(&mut s, json!([]));
    assert!(after.ends_with("K0.2"), "{after}");
    assert!((area - 20.0 * l_flat_mm(0.2)).abs() < 1e-6);
    assert_ne!(dxf(&mut s), dxf_before);
    assert!(note(&mut s, over).0.ends_with("K0.2"));
}

#[test]
fn render_flat_draws_the_flat_and_its_bend_line() {
    let (_dir, mut s) = l_part();
    let req = Request::from_rpc(
        "render",
        Some(json!({"part": "p", "flat": "", "width": 400, "height": 300})),
    )
    .unwrap();
    let a = ryucad::server::answer_live(&mut s, None, None, req).unwrap();
    assert_eq!(
        (a.result["flat"].as_str(), a.result["from"].as_str()),
        (Some("bl"), Some("whole"))
    );
    let png = a.binary.expect("a PNG");
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut px = vec![0; r.output_buffer_size().expect("a size")];
    r.next_frame(&mut px).unwrap();
    let want = ryucad::render::BEND_UP
        .iter()
        .chain(&ryucad::render::BEND_DOWN)
        .copied()
        .collect::<Vec<f32>>();
    let close = |c: &[u8], k: usize| {
        (0..3).all(|i| (f32::from(c[i]) / 255.0 - want[3 * k + i]).abs() < 0.05)
    };
    assert!(
        px.chunks(4).any(|c| close(c, 0) || close(c, 1)),
        "a bend line's colour is drawn"
    );
    let req = Request::from_rpc(
        "render",
        Some(json!({"part": "p", "flat": "", "compare": "HEAD"})),
    )
    .unwrap();
    let e = ryucad::server::answer_live(&mut s, None, None, req).unwrap_err();
    assert_eq!(e.details["param"], "compare");
}

#[test]
fn mesh_get_meshes_the_flat_body_by_its_solid() {
    let (_dir, mut s) = l_part();
    // As JSON: one body, labelled by its solid, its faces the shown
    // body's names.
    let v = must(&mut s, "mesh.get", json!({"part": "p", "flat": ""}));
    assert_eq!(
        (v["flat"].as_str(), v["from"].as_str()),
        (Some("bl"), Some("whole"))
    );
    let bodies = v["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["feature"], "bl");
    let folded = must(&mut s, "mesh.get", json!({"part": "p", "feature": "bl"}));
    let names = |b: &Value| -> std::collections::BTreeSet<String> {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(&bodies[0]), names(&folded["bodies"][0]));
    assert_ne!(bodies[0]["hash"], folded["bodies"][0]["hash"]);
    // As bytes: the same body, decoded as the window decodes it, its box
    // flat along the pattern's z.
    let req = Request::from_rpc(
        "mesh.get",
        Some(json!({"part": "p", "flat": "", "transfer": "compact"})),
    )
    .unwrap();
    let a = ryucad::server::answer_live(&mut s, None, None, req).unwrap();
    let wire = ryucad::mesh::decode(&a.binary.expect("bytes")).unwrap();
    assert_eq!(wire.len(), 1);
    assert_eq!(wire[0].feature, "bl");
    assert_eq!(wire[0].hash, bodies[0]["hash"]);
    // A solid that isn't the part's is refused as flat.get refuses it.
    let e = call(&mut s, "mesh.get", json!({"part": "p", "flat": "nope"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::NotFound, "{e:?}");
}

/// The edges of `solid` from `a` to `b` (mm, in `x` and `y`) at each end
/// of its depth: its vertices' least and greatest `z`.
fn at_both_ends(body: &Value, solid: &str, a: [f64; 2], b: [f64; 2]) -> [String; 2] {
    let zs: Vec<f64> = body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["point"][2].as_f64().unwrap() * 1e3)
        .collect();
    let lo = zs.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = zs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    [lo, hi].map(|z| edge(body, solid, [a[0], a[1], z], [b[0], b[1], z]))
}

/// #1465: an L (web and leg 20 mm, 1.5 mm, R1.5, 445.8 mm long) with a
/// 16 mm tab on each end of its web. Each tab's edge ends on the L's bend
/// line, so the flange notches the bend there. It builds with the volume
/// its pieces give, reads as sheet metal with three bends, and unfolds.
#[test]
fn tabs_on_an_ls_web_ends_notch_its_bend() {
    let (_dir, mut s) = project();
    let (t, r, d) = (1.5, 1.5, 445.8);
    chain(
        &mut s,
        "l",
        "xy",
        &[[20.0, 0.0], [0.0, 0.0], [0.0, 20.0]],
        false,
    );
    base(
        &mut s,
        "bl",
        "l",
        json!({"depth": "445.8 mm", "radius": "1.5 mm"}),
    );
    let b = body(&mut s, "bl");
    let ends = at_both_ends(&b, "bl", [r, 0.0], [20.0, 0.0]);
    add(
        &mut s,
        json!({"type": "flange", "id": "tabs", "edges": ends, "angle": "90 deg", "length": "16 mm"}),
    );
    // Each end: the web trimmed back by r + t along the edge, the L's
    // bend notched as deep, a quarter-turn bend and its straight flange
    // added (16 mm to the outer mould line).
    let ring = core::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r);
    let (edge_len, trim, straight) = (20.0 - r, r + t, 16.0 - (r + t));
    let per_end = -edge_len * trim * t - ring * trim + edge_len * ring + edge_len * t * straight;
    let want = d * section(t, (20.0 - r) + (20.0 - r), &[(Q, r)]) + 2.0 * per_end;
    holds(certified(&mut s, "tabs", "bl"), want);
    // The notch's faces are the flange's.
    let b = body(&mut s, "tabs");
    assert!(
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["origin"]["part"] == "bend_end"),
        "no bend_end face"
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "bl"}));
    assert_eq!(v["bends"].as_array().unwrap().len(), 3, "{v}");
    unfold(&mut s, "u", "bl", json!({}));
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "bl"}));
    assert_eq!(v["state"], "flat", "{v}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "bl"}));
    assert_eq!(f["bend_lines"].as_array().unwrap().len(), 3, "{f}");
}

/// A sketch edit of a base flange's open profile re-solves it and the
/// flange rebuilds (#1492): the edit reached an `unreachable!` that named
/// sweeps, planar faces and holes, not base flanges.
#[test]
fn a_base_flanges_open_profile_edits() {
    let (_dir, mut s) = project();
    let (t, r, d) = (1.5, 1.0, 20.0);
    chain(
        &mut s,
        "u",
        "xy",
        &[[0.0, 30.0], [0.0, 0.0], [40.0, 0.0], [40.0, 30.0]],
        false,
    );
    base(&mut s, "bu", "u", json!({"depth": "20 mm"}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "u", "ops": [
            {"op": "add", "id": "o", "type": "point", "at": [-10.0, -10.0]},
            {"op": "add", "type": "fix", "a": "o"}]}),
    );
    let lose = r + t;
    let straight = (30.0 - lose) + (40.0 - 2.0 * lose) + (30.0 - lose);
    holds(
        certified(&mut s, "bu", "bu"),
        d * section(t, straight, &[(Q, r), (Q, r)]),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "bu"}));
    assert_eq!(v["bends"].as_array().unwrap().len(), 2, "{v}");
}

/// Countersinks and counterbores in a 3 mm plate leave it sheet metal (#1516).
#[test]
fn countersinks_and_counterbores_stay_in_the_slab() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    // reverse: the plate lies in z ∈ [-3, 0], under holes drilled from xy.
    base(
        &mut s,
        "plate",
        "s",
        json!({"thickness": "3 mm", "reverse": true}),
    );
    add(&mut s, json!({"type": "sketch", "id": "h", "plane": "xy"}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "h", "ops": [
            {"op": "add", "id": "k", "type": "point", "at": [15.0, 20.0]},
            {"op": "add", "type": "fix", "a": "k"},
            {"op": "add", "id": "c", "type": "point", "at": [45.0, 20.0]},
            {"op": "add", "type": "fix", "a": "c"}]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "cb", "sketch": "h", "points": ["c"],
        "form": "counterbore", "diameter": "3.4 mm",
        "counterbore": {"diameter": "6.5 mm", "depth": "1.5 mm"},
        "depth": "through_all", "targets": ["plate"]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "csk", "sketch": "h", "points": ["k"],
        "form": "countersink", "diameter": "3.4 mm",
        "countersink": {"diameter": "7 mm", "angle": "90 deg"},
        "depth": "through_all", "targets": ["plate"]}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["bends"], json!([]), "{v}");
    assert!(
        (v["thickness_m"].as_f64().unwrap() - 3e-3).abs() < 1e-12,
        "{v}"
    );
}

/// Flanges that meet at a corner with reliefs: the hint gives the setback
/// that clears them, past radius and thickness and the reliefs (#1464):
/// set back 3 mm, past R + t (2.5 mm) but short of R + t + 1 mm + 0.5 mm,
/// they still meet.
#[test]
fn flanges_meet_hint_counts_the_reliefs() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    base(
        &mut s,
        "plate",
        "s",
        json!({"relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}),
    );
    let b = body(&mut s, "plate");
    let east = edge(&b, "plate", [60.0, 0.0, 1.5], [60.0, 40.0, 1.5]);
    let north = edge(&b, "plate", [60.0, 40.0, 1.5], [0.0, 40.0, 1.5]);
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [east, north], "angle": "90 deg",
               "length": "10 mm", "setback": "3 mm"}),
    );
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "f").unwrap();
    let e = out.as_ref().unwrap_err();
    assert_eq!(e.details["reason"], "flanges_meet", "{e:?}");
    let hint = e.details["hint"].as_str().unwrap();
    assert!(hint.contains("relief"), "{hint}");
}

/// #1464's split: front and back flanged first, then left and right with a
/// setback and `relief` of their own: the second feature takes the relief
/// at every end, so it never asks for one (`relief_needed`).
#[test]
fn a_second_flange_feature_takes_its_relief_at_every_end() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "s",
        "xy",
        &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
        true,
    );
    base(&mut s, "plate", "s", json!({}));
    let b = body(&mut s, "plate");
    let z = 1.5;
    let south = edge(&b, "plate", [0.0, 0.0, z], [60.0, 0.0, z]);
    let north = edge(&b, "plate", [60.0, 40.0, z], [0.0, 40.0, z]);
    let east = edge(&b, "plate", [60.0, 0.0, z], [60.0, 40.0, z]);
    let west = edge(&b, "plate", [0.0, 40.0, z], [0.0, 0.0, z]);
    add(
        &mut s,
        json!({"type": "flange", "id": "fb", "edges": [south, north], "angle": "90 deg",
               "length": "10 mm"}),
    );
    add(
        &mut s,
        json!({"type": "flange", "id": "lr", "edges": [east, west], "angle": "90 deg",
               "length": "10 mm", "setback": "4 mm",
               "relief": {"kind": "rectangular", "width": "1 mm", "depth": "0.5 mm"}}),
    );
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    for (id, out) in &r.features {
        if let Err(e) = out {
            assert_ne!(e.details["reason"], "relief_needed", "{id}: {e:?}");
        }
    }
}

/// #1732: an angle (an L, 20 mm by 14.5 mm, swept 454 mm) with a 90°
/// flange on an end edge of its 20 mm leg unfolds, to two bend lines:
/// the leg's along the length and the tab's across the leg's end. Every
/// long edge of the leg's end face is tried. v0.12.3 refused each
/// `Uncertain` at the tab's bend.
#[test]
fn an_angle_with_a_tab_on_a_legs_end_unfolds() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "sk",
        "zx",
        &[[0.0, 0.0], [20.0, 0.0], [20.0, 14.5]],
        false,
    );
    add(
        &mut s,
        json!({"type": "base_flange", "id": "body", "sketch": "sk", "thickness": "1.5 mm",
               "radius": "1.5 mm", "allowance": {"k_factor": "0.35"}, "depth": "454 mm"}),
    );
    let b = body(&mut s, "body");
    let at = |name: &Value| {
        let v = b["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| &v["name"] == name)
            .unwrap();
        [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap() * 1e3)
    };
    // Line edges on the end face at y = 0 (the sweep's start), longer
    // than the 14.5 mm leg: the 20 mm leg's end edges.
    let ends: Vec<String> = b["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["curve"]["type"] == "line")
        .filter(|e| {
            let (p, q) = (at(&e["start"]), at(&e["end"]));
            let len2 = (0..3).map(|k| (p[k] - q[k]) * (p[k] - q[k])).sum::<f64>();
            p[1].abs() < 1e-6 && q[1].abs() < 1e-6 && len2 > 15.0 * 15.0
        })
        .map(|e| format!("p/body/{}", e["name"].as_str().unwrap()))
        .collect();
    assert!(!ends.is_empty(), "no end edge of the 20 mm leg");
    for edge in &ends {
        add(
            &mut s,
            json!({"type": "flange", "id": "tab", "edges": [edge], "angle": "90 deg",
                   "length": "14 mm", "position": "bend_outside"}),
        );
        let v = must(&mut s, "flat.get", json!({"part": "p"}));
        let lines = v["bend_lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2, "{edge}: {v}");
        for l in lines {
            assert!(
                (l["angle_deg"].as_f64().unwrap() - 90.0).abs() < 1e-9,
                "{edge}: {l}"
            );
            assert!(
                (l["radius_mm"].as_f64().unwrap() - 1.5).abs() < 1e-9,
                "{edge}: {l}"
            );
        }
        must(&mut s, "feature.delete", json!({"part": "p", "id": "tab"}));
    }
}

/// #2237: a notched plate flanged on two neighbouring edges, one flange
/// with a return, answers `flat.get`: the plate less its notches and the
/// bends' trims, plus each flange's and the return's strip. v0.13.3
/// refused it `uncertain` at the notch's inner corner.
#[test]
fn a_return_beside_a_flange_on_the_next_edge_unfolds() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "sk",
        "xy",
        &[
            [5.0, 0.0],
            [195.0, 0.0],
            [195.0, 5.0],
            [200.0, 5.0],
            [200.0, 145.0],
            [195.0, 145.0],
            [195.0, 150.0],
            [5.0, 150.0],
            [5.0, 145.0],
            [0.0, 145.0],
            [0.0, 5.0],
            [5.0, 5.0],
        ],
        true,
    );
    base(
        &mut s,
        "body",
        "sk",
        json!({"thickness": "2 mm", "radius": "2 mm", "allowance": {"k_factor": "0.35"}}),
    );
    let b = body(&mut s, "body");
    let right = edge(&b, "body", [200.0, 5.0, 2.0], [200.0, 145.0, 2.0]);
    let front = edge(&b, "body", [5.0, 0.0, 2.0], [195.0, 0.0, 2.0]);
    let flange = |id: &str, edge: String, length: &str| {
        json!({"type": "flange", "id": id, "edges": [edge], "angle": "90 deg",
               "length": length})
    };
    add(&mut s, flange("sides", right, "20 mm"));
    add(&mut s, flange("ends", front, "17 mm"));
    let b = body(&mut s, "ends");
    let tip = edge(&b, "body", [198.0, 5.0, 20.0], [198.0, 145.0, 20.0]);
    add(&mut s, flange("rets", tip, "16 mm"));

    let v = must(&mut s, "flat.get", json!({"part": "p"}));
    assert_eq!(v["bend_lines"].as_array().unwrap().len(), 3, "{v}");
    let loops = v["loops"].as_array().unwrap();
    assert_eq!(loops.len(), 1, "{v}");
    // Straight past each bend: 20 less a bend at both its ends, 17 less
    // one, 16 less one; each bend 4 mm of the plate or flange it cuts.
    let ba = Q * (2.0 + 0.35 * 2.0);
    let want = 200.0 * 150.0 - 4.0 * 25.0
        + 140.0 * (-4.0 + ba + 12.0 + ba + 12.0)
        + 190.0 * (-4.0 + ba + 13.0);
    let got = loops[0]["area_mm2"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// Flanges `r` round, 20 mm long, on the front (`y = 0`) and, where the
/// second radius isn't 0, the right (`x = 200 mm`) edge of a base flange
/// of the outline `pts` (its first two points the front edge, `right` the
/// right edge's lower end), `t` thick, K-factor 0.35.
fn cornered(
    pts: &[[f64; 2]],
    right: f64,
    t: f64,
    [front, side]: [f64; 2],
) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    chain(&mut s, "sk", "xy", pts, true);
    base(
        &mut s,
        "body",
        "sk",
        json!({"thickness": format!("{t} mm"), "radius": "2 mm",
               "allowance": {"k_factor": "0.35"}}),
    );
    let b = body(&mut s, "body");
    let mut flange = |id: &str, a: [f64; 3], z: [f64; 3], r: f64| {
        let e = edge(&b, "body", a, z);
        add(
            &mut s,
            json!({"type": "flange", "id": id, "edges": [e], "angle": "90 deg",
                   "length": "20 mm", "radius": format!("{r} mm")}),
        );
    };
    flange("front", [pts[0][0], 0.0, t], [pts[1][0], 0.0, t], front);
    if side > 0.0 {
        flange("right", [200.0, right, t], [200.0, 150.0, t], side);
    }
    (dir, s)
}

/// The flange a `bend_blocked` hint of `flat.get` names and the depth, if
/// it gives one, or the flat.
fn blocked(s: &mut Session) -> Result<Value, (String, Option<f64>)> {
    call(s, "flat.get", json!({"part": "p"})).map_err(|e| {
        assert_eq!(e.details["reason"], "bend_blocked", "{e:?}");
        assert_eq!(e.details["entities"][0]["role"], "bend");
        assert_eq!(e.details["entities"][1]["role"], "face");
        let h = e.details["hint"].as_str().unwrap();
        assert!(h.contains(", at p/body/"), "{h}");
        assert!(h.contains("--end-setback, --end-relief"), "{h}");
        let after = |text: &str| h.split_once(text).map(|(_, rest)| rest);
        assert!(h.contains("all in one edit"), "{h}");
        let flange = after(" of flange ").unwrap();
        let deep = after("bend line, ").and_then(|r| r.split_once("mm in"));
        assert_eq!(deep.is_none(), h.contains("in one cut"), "{h}");
        (
            flange.split_once("'s bend").unwrap().0.to_owned(),
            deep.map(|(d, _)| d.parse().unwrap()),
        )
    })
}

/// #2243: `flat.get` of a plate whose flanged edge ends at a chamfer or a
/// shallow notch says `bend_blocked`, naming the flange, and the corner
/// cut back beside the bend as deep as its hint says unfolds, to the area
/// worked out by hand. So does a setback with a relief at the end's vertex.
#[test]
fn a_blocked_bend_ends_hint_unfolds_the_part() {
    let shoelace = |pts: &[[f64; 2]]| {
        (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                0.5 * (a[0] * b[1] - b[0] * a[1])
            })
            .sum::<f64>()
    };
    // The front edge's end, and the corner past it before and after the cut.
    for (t, r, x, corner, deep, cut) in [
        (
            2.0,
            2.0,
            194.0,
            &[[200.0, 6.0]][..],
            4.0,
            &[[194.0, 4.0], [198.0, 4.0], [200.0, 6.0]][..],
        ),
        (
            1.5,
            3.0,
            196.0,
            &[[196.0, 4.0], [200.0, 4.0]],
            4.5,
            &[[196.0, 4.5], [200.0, 4.5]],
        ),
        // Half the sheet's thickness wide.
        (
            2.0,
            2.0,
            199.0,
            &[[199.0, 1.0], [200.0, 1.0]],
            4.0,
            &[[199.0, 4.0], [200.0, 4.0]],
        ),
    ] {
        let outline = |corner: &[[f64; 2]]| {
            let mut pts = vec![[0.0, 0.0], [x, 0.0]];
            pts.extend(corner);
            pts.extend([[200.0, 150.0], [0.0, 150.0]]);
            pts
        };
        let (_dir, mut s) = cornered(&outline(corner), 0.0, t, [r, 0.0]);
        assert_eq!(
            blocked(&mut s).unwrap_err(),
            ("front".to_owned(), Some(deep))
        );
        // Past its bend the flange is `strip` long.
        let strip = Q * (r + 0.35 * t) + 20.0 - (r + t);
        let area = |v: Value| v["loops"][0]["area_mm2"].as_f64().unwrap();

        let e = call(&mut s, "flat.get", json!({"part": "p"})).unwrap_err();
        let hint = e.details["hint"].as_str().unwrap();
        let vertex = &hint[hint.find("p/body/").unwrap()..hint.find(", where").unwrap()];
        must(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "front", "ends": [{"vertex": vertex, "setback": "8 mm",
                   "relief": {"kind": "rectangular", "width": "3 mm", "depth": "1 mm"}}]}),
        );
        let want = shoelace(&outline(corner)) + (x - 8.0) * (strip - (r + t)) - 3.0 * (r + t + 1.0);
        let got = area(blocked(&mut s).unwrap());
        assert!((got - want).abs() < 1e-6, "{got} against {want}");

        let cut = outline(cut);
        let (_dir, mut s) = cornered(&cut, 0.0, t, [r, 0.0]);
        let want = shoelace(&cut) + x * (strip - (r + t));
        let got = area(blocked(&mut s).unwrap());
        assert!((got - want).abs() < 1e-6, "{got} against {want}");
    }
}

/// #2243: with both ends of a flange blocked, the hint names both, and
/// following it unfolds the part, to the area worked out by hand: both set
/// back in one edit, one after the other with the ends it says are set
/// already, or both corners cut back.
#[test]
fn a_flange_blocked_at_both_ends_unfolds_by_its_hint() {
    let (t, r, chamfer) = (2.0, 2.0, 10.0);
    let outline = |deep: Option<f64>| {
        let (a, b) = (chamfer, 200.0 - chamfer);
        let mut pts = vec![[a, 0.0], [b, 0.0]];
        if let Some(d) = deep {
            pts.extend([[b, d], [b + d, d]]);
        }
        pts.extend([[200.0, a], [200.0, 150.0], [0.0, 150.0], [0.0, a]]);
        if let Some(d) = deep {
            pts.extend([[a - d, d], [a, d]]);
        }
        pts
    };
    let long = 200.0 - 2.0 * chamfer;
    let strip = Q * (r + 0.35 * t) + 20.0 - (r + t);
    let plate = 200.0 * 150.0 - chamfer * chamfer;
    let area = |v: Value| v["loops"][0]["area_mm2"].as_f64().unwrap();
    let hint = |s: &mut Session| {
        let e = call(s, "flat.get", json!({"part": "p"})).unwrap_err();
        assert_eq!(e.details["reason"], "bend_blocked", "{e:?}");
        e.details["hint"].as_str().unwrap().to_owned()
    };
    // The vertices named between two texts of a hint.
    let named = |h: &str, from: &str, to: &str| -> Vec<String> {
        let rest = h.split_once(from).unwrap_or_else(|| panic!("{h}")).1;
        let list = rest.split_once(to).unwrap_or_else(|| panic!("{h}")).0;
        list.split(" and ").map(str::to_owned).collect()
    };
    let end = |v: &String| {
        json!({"vertex": v, "setback": "6 mm",
               "relief": {"kind": "rectangular", "width": "3 mm", "depth": "1 mm"}})
    };
    let edit = |s: &mut Session, ends: Vec<Value>| {
        must(
            s,
            "feature.edit",
            json!({"part": "p", "id": "front", "ends": ends}),
        );
    };
    let want = plate + (long - 12.0) * (strip - (r + t)) - 2.0 * 3.0 * (r + t + 1.0);

    let (_dir, mut s) = cornered(&outline(None), 0.0, t, [r, 0.0]);
    let h = hint(&mut s);
    assert!(h.contains("the ends of flange front's bend"), "{h}");
    let both = named(&h, "bend, at ", ", where");
    assert_eq!(both.len(), 2, "{h}");
    edit(&mut s, both.iter().map(end).collect());
    let got = area(blocked(&mut s).unwrap());
    assert!((got - want).abs() < 1e-6, "{got} against {want}");

    // One end alone, whichever: the hint then names the other, and the
    // one set as set.
    for first in &both {
        edit(&mut s, vec![end(first)]);
        let h = hint(&mut s);
        assert!(h.contains("the end of flange front's bend"), "{h}");
        let mut ends = named(&h, "bend, at ", ", where");
        let set = named(&h, "the ends it sets already, ", ", since");
        assert_eq!(&set, std::slice::from_ref(first), "{h}");
        ends.extend(set);
        assert_eq!(ends.len(), 2, "{h}");
        edit(&mut s, ends.iter().map(end).collect());
        let got = area(blocked(&mut s).unwrap());
        assert!((got - want).abs() < 1e-6, "{got} against {want}");
    }

    // Both corners cut back as deep as the hint says.
    let (_, deep) = {
        let (_dir, mut s) = cornered(&outline(None), 0.0, t, [r, 0.0]);
        blocked(&mut s).unwrap_err()
    };
    let deep = deep.unwrap();
    assert_eq!(deep, r + t);
    let (_dir, mut s) = cornered(&outline(Some(deep)), 0.0, t, [r, 0.0]);
    let want = plate - deep * deep + long * (strip - (r + t));
    let got = area(blocked(&mut s).unwrap());
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// #2243: with the next edge flanged too, at the same radius, a larger or
/// a smaller one, the hint gives no depth, and the corner cut back to both
/// flanges' bend lines unfolds with both, to the area worked out by hand.
#[test]
fn a_corner_cut_to_both_flanges_bend_lines_unfolds() {
    let chamfer = [[194.0, 0.0], [200.0, 6.0]];
    let (_dir, mut s) = {
        let mut pts = vec![[0.0, 0.0]];
        pts.extend(chamfer);
        pts.extend([[200.0, 150.0], [0.0, 150.0]]);
        cornered(&pts, 6.0, 2.0, [2.0, 2.0])
    };
    certified(&mut s, "right", "body");
    assert_eq!(blocked(&mut s).unwrap_err().1, None);

    let notch = |x: f64, y: f64| vec![[200.0 - x, 0.0], [200.0 - x, y], [200.0, y]];
    for (t, radii, corner) in [
        // The chamfer's cut, then notches'.
        (
            2.0,
            [2.0, 2.0],
            vec![
                [194.0, 0.0],
                [194.0, 4.0],
                [196.0, 4.0],
                [196.0, 6.0],
                [200.0, 6.0],
            ],
        ),
        (2.0, [2.0, 5.0], notch(7.0, 6.0)),
        (1.5, [3.0, 3.0], notch(4.5, 4.5)),
        (1.5, [3.0, 10.0], notch(11.5, 4.5)),
        (2.0, [10.0, 2.0], notch(4.0, 12.0)),
    ] {
        let mut pts = vec![[0.0, 0.0]];
        pts.extend(&corner);
        pts.extend([[200.0, 150.0], [0.0, 150.0]]);
        let (x, y) = (corner[0][0], corner[corner.len() - 1][1]);
        let (_dir, mut s) = cornered(&pts, y, t, radii);
        // Both flanges built: a flat leaves out one that didn't (#2246).
        certified(&mut s, "right", "body");
        let v = blocked(&mut s).unwrap();
        assert_eq!(v["bend_lines"].as_array().unwrap().len(), 2, "{v}");
        let plate: f64 = (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                0.5 * (a[0] * b[1] - b[0] * a[1])
            })
            .sum();
        let [front, right] = radii.map(|r| Q * (r + 0.35 * t) + 20.0 - 2.0 * (r + t));
        let want = plate + x * front + (150.0 - y) * right;
        let got = v["loops"][0]["area_mm2"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-6, "{radii:?}: {got} against {want}");
    }
}

/// `plated` with a flange `f` along its rim, 20 mm long.
fn flanged() -> (tempfile::TempDir, Session) {
    let (dir, mut s, rim, _) = plated();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    (dir, s)
}

/// Every answer that lays `p`'s sheet flat, by its request.
fn flats(s: &mut Session) -> Vec<(&'static str, ryucad::error::Result<Value>)> {
    let mut asked = |method: &'static str, params: Value| {
        let r = Request::from_rpc(method, Some(params)).unwrap();
        (
            method,
            ryucad::server::answer_live(s, None, None, r).map(|a| a.result),
        )
    };
    vec![
        asked("flat.get", json!({"part": "p"})),
        asked("export", json!({"part": "p", "format": "dxf"})),
        asked(
            "render",
            json!({"part": "p", "flat": "", "width": 40, "height": 30}),
        ),
        asked("mesh.get", json!({"part": "p", "flat": ""})),
        asked(
            "mesh.get",
            json!({"part": "p", "flat": "", "transfer": "compact"}),
        ),
        asked("forms.list", json!({"part": "p"})),
    ]
}

/// #2246: a flat missing what a failing feature makes would be cut wrong,
/// so nothing gives one: refused as the STEP export refuses the part.
#[test]
fn a_flat_missing_a_failing_feature_is_refused() {
    let (_dir, mut s) = flanged();
    must(
        &mut s,
        "drawing.create",
        json!({"part": "p", "drawing": "d"}),
    );
    let mut at = s.root().to_path_buf();
    at.push("parts/p/drawings/d.json");
    let mut file: Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    file["views"] = json!({"v1": {"type": "flat", "sheet": "s1"}});
    std::fs::write(&at, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    s.reload().unwrap();
    for (how, r) in flats(&mut s) {
        assert!(r.is_ok(), "{how}: {r:?}");
    }
    let drawn = |s: &mut Session| call(s, "drawing.get", json!({"part": "p", "drawing": "d"}));
    drawn(&mut s).unwrap();

    // The edit is taken, and the flange no longer builds.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "5 mm"}),
    );
    let step = call(&mut s, "export", json!({"part": "p", "format": "step"})).unwrap_err();
    assert_eq!(step.code, Code::ExportFailed);
    for (how, r) in flats(&mut s) {
        let e = r.expect_err(how);
        assert_eq!(e.code, Code::ExportFailed, "{how}: {e:?}");
        assert_eq!(e.details["failing"], step.details["failing"], "{how}");
        assert_eq!(e.details["failing"][0]["feature"], "f", "{how}");
        assert!(e.message.contains("p/f"), "{how}: {}", e.message);
    }
    // A flat view it can't make fails its drawing, as the kernel's
    // refusals do.
    let e = drawn(&mut s).unwrap_err();
    assert_eq!(e.code, Code::ExportFailed, "{e:?}");
    assert_eq!(e.details["failing"], step.details["failing"]);

    // Mended, it unfolds again.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "0 mm"}),
    );
    for (how, r) in flats(&mut s) {
        assert!(r.is_ok(), "{how}: {r:?}");
    }
    drawn(&mut s).unwrap();
}

/// `method`'s answer's warnings, as `<code> <part>/<feature>`.
fn warned(s: &mut Session, method: &'static str, params: Value) -> Vec<String> {
    let r = Request::from_rpc(method, Some(params)).unwrap();
    let v = ryucad::server::answer_live(s, None, None, r)
        .unwrap_or_else(|e| panic!("{method}: {e:?}"))
        .result;
    let text = |w: &Value, k: &str| w[k].as_str().unwrap_or("?").to_owned();
    let list = v["warnings"].as_array().cloned().unwrap_or_default();
    list.iter()
        .map(|w| {
            assert!(w["error"]["message"].is_string(), "{method}: {w}");
            format!(
                "{} {}/{}",
                text(w, "code"),
                text(w, "part"),
                text(w, "feature")
            )
        })
        .collect()
}

/// #2255: what shows a part as far as it built (`sheet`, `inspect`, a
/// folded `render`) names the features it is missing, in a part, in one
/// that inserts it and in an assembly that places it.
#[test]
fn a_part_shown_without_a_failing_feature_says_so() {
    let (_dir, mut s) = flanged();
    inserting(&mut s, "q", "p");
    must(
        &mut s,
        "part.create",
        json!({"part": "a", "kind": "assembly"}),
    );
    for (id, of) in [("i1", "p"), ("i2", "p"), ("i3", "q")] {
        must(
            &mut s,
            "feature.add",
            json!({"part": "a", "type": "instance", "id": id, "of": of}),
        );
    }
    let rim =
        must(&mut s, "inspect", json!({"part": "p"}))["bodies"][0]["edges"][0]["name"].clone();
    let asked = [
        ("sheet.get", json!({"part": "p"})),
        ("sheet.get", json!({"part": "q", "solid": "ins/plate"})),
        ("inspect", json!({"part": "p"})),
        ("inspect", json!({"part": "p", "feature": "f"})),
        ("inspect", json!({"part": "p", "entity": rim})),
        ("inspect", json!({"part": "q"})),
        ("inspect", json!({"part": "q", "feature": "ins"})),
        (
            "inspect",
            json!({"part": "q", "entity": format!("q/ins/plate/{}", rim.as_str().unwrap())}),
        ),
        ("inspect", json!({"part": "p", "edges": "type=line"})),
        ("inspect", json!({"part": "a"})),
        ("inspect", json!({"part": "a", "feature": "i1"})),
        ("render", json!({"part": "p", "width": 40, "height": 30})),
        ("render", json!({"part": "q", "width": 40, "height": 30})),
        ("render", json!({"part": "a", "width": 40, "height": 30})),
        ("render", json!({"width": 40, "height": 30})),
    ];
    for (method, params) in &asked {
        let w = warned(&mut s, method, params.clone());
        assert!(w.is_empty(), "{method} {params}: {w:?}");
    }
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "5 mm"}),
    );
    for (method, params) in &asked {
        let w = warned(&mut s, method, params.clone());
        assert_eq!(w, ["feature_failed p/f"], "{method} {params}");
    }
    // What fails because of it is counted, not said again (#2265).
    for i in 0..7 {
        add(
            &mut s,
            json!({"type": "box", "id": format!("c{i}"), "operation": "cut", "targets": ["plate"],
                   "params": {"x": 5, "y": 5, "z": 5}, "placement": {"origin": [10 * i + 10, 20, -1]}}),
        );
    }
    let v = must(&mut s, "inspect", json!({"part": "a"}));
    let w = v["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(
        (&w[0]["feature"], &w[0]["dependents"]),
        (
            &json!("f"),
            &json!({"count": 7, "first": ["c0", "c1", "c2", "c3", "c4"]})
        )
    );
    let text = w[0]["message"].as_str().unwrap();
    assert!(
        text.starts_with("part p: feature f fails, so what it makes is missing here: "),
        "{text}"
    );
    assert!(
        text.ends_with("; 7 more fail because of it: c0, c1, c2, c3, c4, …"),
        "{text}"
    );
    // The feature that built is itself whole.
    let w = warned(&mut s, "inspect", json!({"part": "p", "feature": "plate"}));
    assert!(w.is_empty(), "{w:?}");
}

/// #2255: `sheet` warns of what its own solid is missing, not another's.
#[test]
fn a_sheet_says_nothing_of_another_solids_failure() {
    let (_dir, mut s) = flanged();
    add(
        &mut s,
        json!({"type": "box", "id": "block", "params": {"x": 5, "y": 5, "z": 5},
               "placement": {"origin": [0, 0, 50]}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "gone", "operation": "cut", "targets": ["block"],
               "params": {"x": 50, "y": 50, "z": 50}, "placement": {"origin": [-10, -10, 40]}}),
    );
    assert!(warned(&mut s, "sheet.get", json!({"part": "p"})).is_empty());
    let w = warned(&mut s, "inspect", json!({"part": "p"}));
    assert_eq!(w, ["feature_failed p/gone"]);
}

/// A failing feature of another solid leaves a whole solid's flat alone.
#[test]
fn a_flat_is_answered_while_only_another_solid_fails() {
    let (_dir, mut s) = flanged();
    let whole = must(&mut s, "flat.get", json!({"part": "p"}));
    add(
        &mut s,
        json!({"type": "box", "id": "block", "params": {"x": 5, "y": 5, "z": 5},
               "placement": {"origin": [0, 0, 50]}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "gone", "operation": "cut", "targets": ["block"],
               "params": {"x": 50, "y": 50, "z": 50}, "placement": {"origin": [-10, -10, 40]}}),
    );
    let step = call(&mut s, "export", json!({"part": "p", "format": "step"})).unwrap_err();
    assert_eq!(step.details["failing"][0]["feature"], "gone");
    let v = must(&mut s, "flat.get", json!({"part": "p"}));
    assert_eq!(v["loops"], whole["loops"]);
    must(&mut s, "export", json!({"part": "p", "format": "dxf"}));
}

/// Part `part` made, holding insert `ins` of `of` as it is now.
fn inserting(s: &mut Session, part: &str, of: &str) {
    must(s, "part.create", json!({"part": part}));
    must(
        s,
        "feature.add",
        json!({"part": part, "type": "insert", "id": "ins", "of": of}),
    );
}

/// The flat and the DXF of `part`'s `solid`. An inserted sheet has no base
/// flange here, so each bend it has is given its allowance.
fn inserted_flats(s: &mut Session, part: &str, solid: &str) -> [ryucad::error::Result<Value>; 2] {
    let sheet = must(s, "sheet.get", json!({"part": part, "solid": solid}));
    let bends: Vec<Value> = sheet["bends"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| json!({"bend": b["bend"], "k_factor": "0.35"}))
        .collect();
    let asked = json!({"part": part, "solid": solid, "bends": bends});
    let mut dxf = asked.clone();
    dxf["format"] = json!("dxf");
    [call(s, "flat.get", asked), call(s, "export", dxf)]
}

/// #2246: an insert shows its source as far as it built and doesn't fail,
/// so the sheet it brings is refused for what failed there, one part away
/// or two, named by that part.
#[test]
fn a_flat_missing_an_inserted_parts_failing_feature_is_refused() {
    let (_dir, mut s) = flanged();
    inserting(&mut s, "q", "p");
    inserting(&mut s, "r", "q");
    let shown = [("q", "ins/plate"), ("r", "ins/ins/plate")];
    for (part, solid) in shown {
        for r in inserted_flats(&mut s, part, solid) {
            assert!(r.is_ok(), "{part}/{solid}: {r:?}");
        }
    }
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "5 mm"}),
    );
    let own = call(&mut s, "flat.get", json!({"part": "p"})).unwrap_err();
    for (part, solid) in shown {
        for r in inserted_flats(&mut s, part, solid) {
            let e = r.expect_err(solid);
            assert_eq!(e.code, Code::ExportFailed, "{solid}: {e:?}");
            assert_eq!(e.details["failing"], own.details["failing"], "{solid}");
            assert_eq!(e.details["failing"][0]["part"], "p", "{solid}");
            assert_eq!(e.details["failing"][0]["feature"], "f", "{solid}");
            assert!(e.message.contains("p/f"), "{solid}: {}", e.message);
        }
    }
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "0 mm"}),
    );
    for (part, solid) in shown {
        for r in inserted_flats(&mut s, part, solid) {
            assert!(r.is_ok(), "{part}/{solid}: {r:?}");
        }
    }
}

/// What fails in an inserted part's other solid, or in another insert,
/// leaves the sheet whole; until the sheet is cut by it.
#[test]
fn a_flat_is_answered_while_another_inserted_solid_fails() {
    let (_dir, mut s) = flanged();
    add(
        &mut s,
        json!({"type": "box", "id": "block", "params": {"x": 5, "y": 5, "z": 5},
               "placement": {"origin": [10, 10, -1]}}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "gone", "operation": "cut", "targets": ["block"],
               "params": {"x": 50, "y": 50, "z": 50}, "placement": {"origin": [-10, -10, -20]}}),
    );
    inserting(&mut s, "q", "p");
    for r in inserted_flats(&mut s, "q", "ins/plate") {
        assert!(r.is_ok(), "{r:?}");
    }
    must(
        &mut s,
        "feature.add",
        json!({"part": "q", "type": "boolean", "id": "less", "op": "subtract",
               "target": "ins/plate", "tools": ["ins/block"]}),
    );
    for r in inserted_flats(&mut s, "q", "ins/plate") {
        let e = r.unwrap_err();
        assert_eq!(e.code, Code::ExportFailed, "{e:?}");
        let failing = e.details["failing"].as_array().unwrap();
        assert_eq!(failing.len(), 1, "{failing:?}");
        assert_eq!(failing[0]["part"], "p");
        assert_eq!(failing[0]["feature"], "gone");
    }
}

/// A feature whose file can't be read says nothing of what it acts on, so
/// it may be missing from any solid; one that says is judged by it. What
/// follows a failing feature in the solid's chain fails through it, and
/// both are named.
#[test]
fn a_flat_is_refused_for_what_cant_be_read_and_what_follows_a_failure() {
    let (dir, mut s) = flanged();
    add(
        &mut s,
        json!({"type": "box", "id": "c", "operation": "cut", "targets": ["plate"],
               "params": {"x": 5, "y": 5, "z": 5}, "placement": {"origin": [10, 10, -1]}}),
    );
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "5 mm"}),
    );
    let e = call(&mut s, "flat.get", json!({"part": "p"})).unwrap_err();
    let names = |e: &ryucad::error::Error| -> Vec<String> {
        e.details["failing"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["feature"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        (e.code, names(&e)),
        (Code::ExportFailed, vec!["f".into(), "c".into()])
    );
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "setback": "0 mm"}),
    );
    must(&mut s, "flat.get", json!({"part": "p"}));
    std::fs::write(dir.path().join("parts/p/features/c.json"), "<<<<<<< ours\n").unwrap();
    s.reload().unwrap();
    let e = call(&mut s, "flat.get", json!({"part": "p"})).unwrap_err();
    assert_eq!((e.code, names(&e)), (Code::ExportFailed, vec!["c".into()]));
}

/// With an unfold in force, a cut in the flat that fails is missing from
/// the redrawn pattern too.
#[test]
fn an_unfold_in_force_with_a_failing_cut_is_refused() {
    let (_dir, mut s) = unfolded();
    must(&mut s, "flat.get", json!({"part": "p"}));
    let solid = must(&mut s, "flat.get", json!({"part": "p"}))["solid"].clone();
    add(
        &mut s,
        json!({"type": "box", "id": "all", "operation": "cut", "targets": [solid],
               "params": {"x": 900, "y": 900, "z": 900}, "placement": {"origin": [-450, -450, -450]}}),
    );
    let e = call(&mut s, "flat.get", json!({"part": "p"})).unwrap_err();
    assert_eq!(e.code, Code::ExportFailed, "{e:?}");
    assert_eq!(e.details["failing"][0]["feature"], "all");
}

/// #2282: a back wall whose ends lie in the planes of the two side
/// flanges' outer faces, behind notches that part it from them, builds and
/// unfolds.
#[test]
fn a_flange_ends_in_line_with_two_others_outer_faces() {
    let (_dir, mut s) = project();
    chain(
        &mut s,
        "sk",
        "xy",
        &[
            [-1.5, 0.0],
            [10.5, 0.0],
            [10.5, 1.2],
            [96.5, 1.2],
            [96.5, 0.0],
            [108.5, 0.0],
            [108.5, 71.2],
            [105.0, 71.2],
            [105.0, 72.7],
            [108.5, 72.7],
            [108.5, 76.0],
            [-1.5, 76.0],
            [-1.5, 72.7],
            [2.0, 72.7],
            [2.0, 71.2],
            [-1.5, 71.2],
        ],
        true,
    );
    base(
        &mut s,
        "body",
        "sk",
        json!({"radius": "1.5 mm", "allowance": {"k_factor": "0.44"}}),
    );
    let b = body(&mut s, "body");
    let right = edge(&b, "body", [108.5, 0.0, 1.5], [108.5, 71.2, 1.5]);
    let left = edge(&b, "body", [-1.5, 0.0, 1.5], [-1.5, 71.2, 1.5]);
    let back = edge(&b, "body", [-1.5, 76.0, 1.5], [108.5, 76.0, 1.5]);
    add(
        &mut s,
        json!({"type": "flange", "id": "sides", "edges": [right, left], "angle": "90 deg",
               "length": "31 mm"}),
    );
    add(
        &mut s,
        json!({"type": "flange", "id": "back", "edges": [back], "angle": "90 deg",
               "length": "51 mm"}),
    );
    let v = must(&mut s, "flat.get", json!({"part": "p"}));
    assert_eq!(v["bend_lines"].as_array().unwrap().len(), 3, "{v}");
    // The outline less the bends' trims, plus each flange's strip.
    let loops = v["loops"].as_array().unwrap();
    assert_eq!(loops.len(), 1, "{v}");
    let ba = Q * (1.5 + 0.44 * 1.5);
    let want = 110.0 * 76.0 - 86.0 * 1.2 - 2.0 * 3.5 * 1.5
        + 2.0 * 71.2 * (-3.0 + ba + 28.0)
        + 110.0 * (-3.0 + ba + 48.0);
    let got = loops[0]["area_mm2"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}
