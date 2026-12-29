//! Faces on or a residue off a periodic surface's seam (design 1512,
//! #1717 and #1767): seeded bodies whose loops lie on a seam, or within a
//! residue of it, mesh with no fault. A face closed along its own edge on
//! a torus's seam (#1767's kind) faulted `BadDomain` before ryukei 31.A;
//! cuts on and off the seams of a torus, a cylinder and a sphere, exact
//! and tolerant, already meshed and are held to it.

use ryukei::BooleanError;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Vector3};
use ryukei::mesh::{BodyMesh, MeshParams, check_mesh, tessellate};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{Error, primitive};
use ryukei_testkit::Lcg;
use ryukei_testkit::mesh::volume_and_area;
use ryukei_testkit::tolerant_bytes::{tolerant_case, tolerant_with};

/// Residues off a seam: none, rounding's, and up to the resolution's.
const RESIDUES: [f64; 9] = [0.0, 1e-16, -1e-16, 1e-12, -1e-12, 1e-9, -1e-9, 5e-9, -5e-9];

/// Meshes `b`, which must give no fault and a sound mesh.
fn meshed(b: &Body, chord: f64, what: &str) -> BodyMesh {
    let m = tessellate(b, &MeshParams::new(chord, 0.5)).unwrap();
    assert!(m.faults.is_empty(), "{what}: {:?}", m.faults);
    assert_eq!(check_mesh(b, &m), Ok(()), "{what}");
    m
}

/// A boolean the grammar may refuse (contacts rounding can't settle), or
/// its body.
fn subtract(target: &Body, tools: &[&Body]) -> Option<Body> {
    let tools: Vec<Tool> = tools
        .iter()
        .enumerate()
        .map(|(i, b)| Tool {
            key: ToolKey(i as u128 + 1),
            body: b,
            place: Rigid::IDENTITY,
        })
        .collect();
    match boolean(OpKey(9), BooleanOp::Subtract, target, &tools) {
        Ok((b, _)) => Some(b),
        Err(Error::InvalidBoolean(
            BooleanError::NonManifold { .. }
            | BooleanError::Uncertain { .. }
            | BooleanError::AtConeTip { .. },
        )) => None,
        Err(e) => panic!("unexpected {e:?}"),
    }
}

/// Faces of `b` closed along an edge of their own (both its fins theirs).
fn closed_along_own_edge(b: &Body) -> usize {
    b.faces()
        .filter(|&f| {
            let mut edges: Vec<_> = b
                .face_loops(f)
                .flat_map(|l| b.loop_fins(l).map(|fin| b.fin(fin).unwrap().edge))
                .collect();
            let n = edges.len();
            edges.sort();
            edges.dedup();
            edges.len() < n
        })
        .count()
}

/// #1767's kind, seeded: a torus less a coaxial rod whose cap lies in the
/// torus's middle plane, so the rod's rim runs on the torus's inner
/// equator (its seam), and less a block under that plane across the tube,
/// which splits the rim into arcs. Each rod and block a residue off.
///
/// The rim's arcs outside the block have the torus's face on both sides.
/// Until ryukei 33.A the boolean kept them, a face closed along its own
/// edge; since 33.A (#1951) `boolean::merge` takes such an edge out,
/// like the rings of #890 and #1031, since it bounds nothing. Either
/// outcome is sound: every case built must pass the check and mesh, and
/// both are counted. The closed face's own meshing (31.A) is held by
/// recorded bodies, `recorded_faces_closed_along_a_torus_seam_mesh`.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, minutes in debug")]
fn faces_closed_along_a_torus_seam_mesh() {
    let mut g = Lcg::new(1767);
    let (mut closed, mut merged) = (0, 0);
    for i in 0..48 {
        let major = 0.75 + g.next_f64(0.0, 1.0);
        let minor = 0.1 + 0.25 * g.next_f64(0.0, 1.0);
        let w = 0.1 + 0.4 * g.next_f64(0.0, 1.0);
        let quarter = (4.0 * g.next_f64(0.0, 1.0)) as usize % 4;
        let mut residue = || RESIDUES[(9.0 * g.next_f64(0.0, 1.0)) as usize % 9];
        let (dr, dz, db) = if i < 8 {
            (0.0, 0.0, 0.0)
        } else {
            (residue(), residue(), residue())
        };
        let torus = primitive::torus(OpKey(1), major, minor, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let at = Rigid::translation(Vector3::new(0.0, 0.0, -2.0 + dz));
        let rod = primitive::cylinder(OpKey(2), major - minor + dr, 2.0, &at)
            .unwrap()
            .0;
        let (lo, hi) = (major - minor - 0.2, major + minor + 0.2);
        let (size, corner) = match quarter {
            0 => ([hi - lo, w], [lo, -w / 2.0]),
            1 => ([w, hi - lo], [-w / 2.0, lo]),
            2 => ([hi - lo, w], [-hi, -w / 2.0]),
            _ => ([w, hi - lo], [-w / 2.0, -hi]),
        };
        let at = Rigid::translation(Vector3::new(corner[0], corner[1], -0.5 + db));
        let block = primitive::block(OpKey(3), size[0], size[1], 0.5, &at)
            .unwrap()
            .0;
        let Some(b) = subtract(&torus, &[&rod, &block]) else {
            continue;
        };
        let what = format!("case {i}: R {major}, r {minor}, {dr:e} {dz:e} {db:e}");
        assert_eq!(ryukei::check::check(&b), [], "{what}");
        if closed_along_own_edge(&b) > 0 {
            closed += 1;
        } else {
            merged += 1;
        }
        meshed(&b, 1e-2, &what);
    }
    // Refusals are few: 3 of the 48 on 31.A's prototype. Since 33.A every
    // case built has its rim merged away (45 of 45).
    println!("{closed} closed along their own edge, {merged} merged");
    assert!(
        closed + merged >= 40,
        "only {} of 48 built",
        closed + merged
    );
}

/// A body of `tests/data`.
fn recorded(name: &str) -> Body {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name),
    )
    .unwrap();
    ryukei::codec::decode_body(&bytes).unwrap()
}

/// #1767's kind as the boolean built it before ryukei 33.A merged the
/// rim away (#1951), recorded so the meshing of a face closed along its
/// own edge on a torus's seam (31.A) doesn't rest on the boolean keeping
/// one. Exact: a torus of R 1, r 0.25 less a rod of radius 0.75 whose cap
/// lies in its middle plane and a block 0.3 wide across the tube below.
/// Tolerant: #1767's own case's tolerant twin (`tolerant` moves of
/// 1e-7), its edges carrying their own tolerances. Both were recorded
/// from main at 72294bd34 with 33.A's merge branch taken out.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, minutes in debug")]
fn recorded_faces_closed_along_a_torus_seam_mesh() {
    for (name, tolerant) in [
        ("torus_seam_closed_exact.body", false),
        ("torus_seam_closed_tolerant.body", true),
    ] {
        let b = recorded(name);
        assert_eq!(closed_along_own_edge(&b), 1, "{name}");
        let wide = b
            .edges()
            .any(|e| b.edge(e).unwrap().tolerance != ryukei::tol::Tolerance::RESOLUTION);
        assert_eq!(wide, tolerant, "{name}");
        assert_eq!(ryukei::check::check(&b), [], "{name}");
        meshed(&b, 1e-2, name);
    }
}

fn hex(h: &str) -> Vec<u8> {
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect()
}

/// #1767's own case, exact and made tolerant by each of the `tolerant`
/// target's moves along seeded directions: every twin the boolean builds
/// meshes. Before 31.A each faulted `BadDomain` on the torus's face.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, minutes in debug")]
fn the_1767_case_meshes_exact_and_tolerant() {
    let base = hex(concat!(
        "4949ebebebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb",
        "ffffebebebebebebebebebebebebebebebebff0000043eebebebebebebebebebeb",
    ));
    let mut g = Lcg::new(1512);
    let mut built = 0;
    for pick in 0..4u8 {
        for k in 0..6 {
            let mut data = base.clone();
            data[0] = 0x48 + pick;
            data.resize(2 + 0x49, 0xeb);
            if k > 0 {
                data.extend((0..64).map(|_| (256.0 * g.next_f64(0.0, 1.0)) as u8));
            }
            let Some(case) = tolerant_case(&data) else {
                continue;
            };
            for (twin, c) in [("exact", &case.exact), ("tolerant", &case.tolerant)] {
                let tools: Vec<&Body> = c.tools.iter().collect();
                assert_eq!(c.op, BooleanOp::Subtract);
                let Some(b) = subtract(&c.target, &tools) else {
                    continue;
                };
                built += 1;
                meshed(
                    &b,
                    1e-2,
                    &format!("{twin}, move {}, directions {k}", case.by),
                );
            }
        }
    }
    assert!(built >= 30, "only {built} built");
}

/// A torus, a sphere and a cylinder, each less the half space on one side
/// of a plane through its axis or across it: on a seam where the plane
/// holds one, then a residue off. Each meshes with no fault, and its
/// volume is the exact cut's within the chord times the area; and so do
/// tolerant twins, the cut's edges moved by up to a micrometre.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, minutes in debug")]
fn cuts_on_and_off_a_seam_mesh() {
    let chord = 1e-3;
    let prims = [
        (
            "torus",
            primitive::torus(OpKey(1), 1.0, 0.25, &Rigid::IDENTITY)
                .unwrap()
                .0,
        ),
        (
            "sphere",
            primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
                .unwrap()
                .0,
        ),
        (
            "cylinder",
            primitive::cylinder(OpKey(1), 1.0, 1.0, &Rigid::IDENTITY)
                .unwrap()
                .0,
        ),
    ];
    let axes = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    for (name, p) in &prims {
        for (k, &n) in axes.iter().enumerate() {
            let cut = |e: f64| {
                // The block fills `x_k < e` near the body.
                let mut at = Vector3::new(-2.0, -2.0, -2.0) + n * (e - 2.0);
                if *name == "cylinder" && k != 2 {
                    at += Vector3::new(0.0, 0.0, 0.5);
                }
                let tool = primitive::block(OpKey(2), 4.0, 4.0, 4.0, &Rigid::translation(at));
                subtract(p, &[&tool.unwrap().0]).expect("a cut")
            };
            let exact = cut(0.0);
            let (v0, area) = volume_and_area(&meshed(&exact, chord, name));
            let near = |b: &Body, what: &str| {
                let (v, _) = volume_and_area(&meshed(b, chord, what));
                assert!((v - v0).abs() <= chord * area, "{what}: {v} against {v0}");
            };
            for &e in &RESIDUES[1..] {
                near(&cut(e), &format!("{name} cut at x{k} = {e:e}"));
            }
            for by in [1e-16, 1e-12, 1e-9, 1e-8, 1e-7, 1e-6] {
                for sign in [1.0, -1.0] {
                    let twin =
                        tolerant_with(OpKey(4), &exact, by, |_| n * sign, |_| n * sign).unwrap();
                    near(&twin, &format!("{name} cut at x{k}, moved {:e}", by * sign));
                }
            }
        }
    }
}
