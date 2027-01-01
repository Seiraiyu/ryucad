//! Fixtures for the re-trim's tests.

use crate::boolean::{BooleanOp, Tool, boolean};
use crate::geom::{Box3, Curve, Point3, Rigid, Surface, Vector3};
use crate::name::Derive;
use crate::name::{FaceRole, Name, OpKey, Role, ToolKey};
use crate::primitive;
use crate::topo::{Body, EntityId, FaceId};

pub(crate) const K: OpKey = OpKey(0x13a0);

pub(crate) fn block() -> Body {
    primitive::block(K, 1.0, 0.6, 0.4, &Rigid::IDENTITY)
        .unwrap()
        .0
}

pub(crate) fn face_of(b: &Body, r: FaceRole) -> FaceId {
    match b.by_name(Name::derive(K, Role::Face(r), &[])) {
        Some(EntityId::Face(f)) => f,
        _ => panic!("no face {r:?}"),
    }
}

/// A plate 1 × 1 × 0.2 with a boss of radius 0.1, 0.15 high, at the
/// middle of its top.
pub(crate) fn bossed() -> Body {
    let (plate, _) = primitive::block(K, 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
    let (boss, _) = primitive::cylinder(OpKey(0x13a1), 0.1, 0.15, &Rigid::IDENTITY).unwrap();
    boolean(
        OpKey(0x13a2),
        BooleanOp::Unite,
        &plate,
        &[Tool {
            key: ToolKey(1),
            body: &boss,
            place: Rigid::translation(Vector3::new(0.5, 0.5, 0.2)),
        }],
    )
    .unwrap()
    .0
}

use super::retrim;
use crate::tweak::Motion;
use crate::tweak::engine::Changes;
use std::collections::BTreeMap;

/// The changes that raise a block's top by `dz`.
pub(crate) fn raised(b: &Body, dz: f64) -> Changes {
    let top = face_of(b, FaceRole::PlusZ);
    let up = Rigid::translation(Vector3::new(0.0, 0.0, dz));
    Changes {
        motion: BTreeMap::from([(top, Motion::Rigid(up))]),
        surface: BTreeMap::from([(top, b.surfaces[b.faces[top].surface].transformed(&up))]),
        ..Changes::default()
    }
}

fn volume(b: &Body) -> f64 {
    assert_eq!(crate::check::check(b), []);
    let m = crate::mesh::tessellate(b, &crate::mesh::MeshParams::new(1e-3, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

#[test]
fn a_raised_top_through_the_re_trim_is_the_taller_box() {
    let b = block();
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let (o, _) = retrim(OpKey(0x13a9), &b, &raised(&b, 0.1), &m).unwrap();
    assert_eq!(
        (o.faces().count(), o.edges().count(), o.vertices().count()),
        (6, 12, 8)
    );
    assert!((volume(&o) - 0.6 * 0.5).abs() < 1e-9);
    assert_eq!(crate::check::check_intersections(&o), []);
}

#[test]
fn a_sheet_is_refused_before_the_re_trim() {
    let b = block();
    let (s, _) = crate::sheet::extract(
        OpKey(0x13aa),
        &b,
        &[b.faces[face_of(&b, FaceRole::PlusZ)].name],
    )
    .unwrap();
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let c = Changes::default();
    assert!(matches!(
        retrim(OpKey(0x13ab), &s, &c, &m),
        Err(crate::Error::NotASolid { .. })
    ));
}

fn all_names(b: &Body) -> Vec<Name> {
    let mut n: Vec<Name> = b
        .faces()
        .map(|f| b.faces[f].name)
        .chain(b.edges().map(|e| b.edges[e].name))
        .chain(b.vertices().map(|v| b.vertices[v].name))
        .collect();
    n.sort();
    n
}

#[test]
fn a_raised_top_through_the_re_trim_keeps_every_name() {
    let b = block();
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let (o, j) = retrim(OpKey(0x13a9), &b, &raised(&b, 0.1), &m).unwrap();
    assert_eq!(all_names(&o), all_names(&b));
    use crate::name::Event;
    // Nothing created or deleted, and no scaffolding in the journal.
    assert!(
        j.events().iter().all(|e| matches!(e, Event::Modified(_))),
        "{:?}",
        j.events()
    );
}

#[test]
fn a_raised_tops_journal_is_the_fixed_engines() {
    use crate::tweak::{MoveSpec, Topology, move_faces};
    let b = block();
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let (_, j) = retrim(OpKey(0x13a9), &b, &raised(&b, 0.1), &m).unwrap();
    let spec = MoveSpec {
        faces: vec![b.faces[face_of(&b, FaceRole::PlusZ)].name],
        motion: Rigid::translation(Vector3::new(0.0, 0.0, 0.1)),
        tangent: false,
        topology: Topology::Keep,
        blends: Default::default(),
    };
    let (_, fixed) = move_faces(OpKey(0x13a9), &b, &spec).unwrap();
    let set = |j: &crate::name::Journal| {
        let mut e: Vec<String> = j.events().iter().map(|e| format!("{e:?}")).collect();
        e.sort();
        e
    };
    assert_eq!(set(&j), set(&fixed));
}

#[test]
fn only_an_uncertain_vertex_re_trims() {
    use crate::{Error, TweakError};
    let b = block();
    let un = |at| Error::from(TweakError::Uncertain { at });
    let v = b.vertices().next().unwrap();
    let e = b.edges().next().unwrap();
    let f = b.faces().next().unwrap();
    assert!(super::takes(&b, &un(b.vertices[v].name)));
    assert!(!super::takes(&b, &un(b.edges[e].name)));
    assert!(!super::takes(&b, &un(b.faces[f].name)));
    // A name the body hasn't (a trace's, a working entity's).
    assert!(!super::takes(&b, &un(Name::from_u128(0x13ac))));
    assert!(!super::takes(
        &b,
        &Error::from(TweakError::TangencyBroken {
            edge: b.edges[e].name,
        })
    ));
}

#[test]
fn an_offsets_reach_is_its_distance() {
    // `motion::apply` needs a normal to offset a point; the reach reads
    // the distance itself.
    let b = block();
    let top = face_of(&b, FaceRole::PlusZ);
    let c = Changes {
        motion: BTreeMap::from([(top, Motion::Offset(-0.3))]),
        ..Changes::default()
    };
    assert_eq!(super::reach(&b, &c), 0.3);
}

// Faces deleted through the re-trim (13.B): `Changes::deleted`.

/// `b` with `faces` taken away through the re-trim alone.
fn deleted(b: &Body, faces: &[FaceId]) -> Result<(Body, crate::name::Journal), crate::Error> {
    let ch = Changes {
        deleted: faces.iter().copied().collect(),
        ..Changes::default()
    };
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    retrim(OpKey(0x13b9), b, &ch, &m)
}

/// The faces of `b` that aren't planes.
fn curved(b: &Body) -> Vec<FaceId> {
    b.faces()
        .filter(|&f| {
            !matches!(
                b.surfaces[b.faces[f].surface],
                crate::geom::Surface::Plane(_)
            )
        })
        .collect()
}

#[test]
fn a_deleted_faces_neighbours_grow_to_meet() {
    let b = block();
    let e = b
        .edges()
        .find(|&e| {
            let fs: Vec<FaceId> = b
                .edge_fins(e)
                .map(|fin| b.loops[b.fins[fin].loop_].face)
                .collect();
            fs.contains(&face_of(&b, FaceRole::PlusZ))
                && fs.contains(&face_of(&b, FaceRole::MinusY))
        })
        .unwrap();
    let (r, _) = crate::blend::blend(
        OpKey(0x13b8),
        &b,
        &[crate::blend::EdgeBlend {
            edge: b.edges[e].name,
            kind: crate::blend::BlendKind::Fillet { radius: 0.1 },
        }],
    )
    .unwrap();
    let (o, _) = deleted(&r, &curved(&r)).unwrap();
    assert_eq!(o.faces().count(), 6);
    assert!((volume(&o) - 0.24).abs() < 1e-6);
}

#[test]
fn a_region_of_every_face_is_seeded_by_its_one_unclipped_piece() {
    // Every edge of the block rounded: the 20 blend faces touch all six
    // planes, so no face is outside the region and each plane's one
    // closed piece seeds the walk (its inner points lie in the strip it
    // grew by, outside the old face).
    let b = block();
    let edges: Vec<crate::blend::EdgeBlend> = b
        .edges()
        .map(|e| crate::blend::EdgeBlend {
            edge: b.edges[e].name,
            kind: crate::blend::BlendKind::Fillet { radius: 0.05 },
        })
        .collect();
    let (r, _) = crate::blend::blend(OpKey(0x13b7), &b, &edges).unwrap();
    let blends = curved(&r);
    assert_eq!(blends.len(), 20);
    let (o, _) = deleted(&r, &blends).unwrap();
    assert_eq!(o.faces().count(), 6);
    assert!((volume(&o) - 0.24).abs() < 1e-6);
}

#[test]
fn a_slabs_side_reaches_the_region_s_side() {
    // Nothing meets the four faces running past the deleted side:
    // `delete::grow` reads this as GapNotHealed.
    let b = block();
    assert!(matches!(
        deleted(&b, &[face_of(&b, FaceRole::PlusX)]),
        Err(crate::Error::InvalidTweak(
            crate::TweakError::RegionTooSmall { .. }
        ))
    ));
}

/// NIST FTC 07's seam pair (#652, design 551; public domain): a pipe-like
/// round's straight run (a cylinder, a working face) and its corner torus
/// (outside the region, across a frontier edge), tangent along the circle
/// they share, cut from the input and from the re-trim's working body
/// (plan 18.C, Task 1). Carried past the circle, the cylinder crosses the
/// torus along curves leaving it, so neither face keeps off the other
/// beside the seam: the seam built from the input's edge as the re-trim
/// builds it (`seam_for`) is withheld (Decision 4), and the pair is traced
/// whole as before. Task 1 found no FTC 07 pair the rule settles.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_07s_seam_pair_crossing_past_its_seam_is_withheld() {
    use crate::codec::decode_body;
    use crate::intersect::known_seam;
    let input = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_input.body"
    ))
    .unwrap();
    let work = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_work.body"
    ))
    .unwrap();
    // The edge both input faces use.
    let e = input
        .edges()
        .find(|&e| input.edge_fins(e).count() == 2)
        .expect("the seam edge");
    let fins: Vec<_> = input.edge_fins(e).collect();
    let face = |fin| input.loops[input.fins[fin].loop_].face;
    // Working faces carry their input faces' names.
    let working = |f: FaceId| match work.by_name(input.faces[f].name) {
        Some(EntityId::Face(w)) => w,
        _ => panic!("no working face for {f:?}"),
    };
    let (wa, wb) = (working(face(fins[0])), working(face(fins[1])));
    let seam = super::body::seam_for(
        &input,
        e,
        (&work, wa),
        (&work, wb),
        crate::intersect::SeamKind::Running,
    )
    .expect("tangent all along, with pcurves");
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    assert!(known_seam((&work, wa), (&work, wb), &[seam], &m).is_err());
}

/// FTC 07's torus/cylinder pair (#652, pairs 3 and 4), from the same
/// cuts as the guard above, with the run stopped at its seam (design
/// 642): the torus stays outside the region, so the seam is a frontier
/// one, and the cylinder's pcurve along it is iso at its own box's end.
/// Stopped half a strip past the circle, the run lies on its side of the
/// circle's plane outside the strip, the torus on the other: met along
/// the circle by the section plane.
///
/// The run is a whole turn and the seam a quarter of its end circle, so
/// the rest of the stopped rim lies past the circle's plane, but apart
/// from the torus face: the section plane leaves those parts out on a
/// stopped pair (plan 19.B, Decision 1).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_07s_seam_pair_is_met_once_its_run_stops() {
    use crate::codec::decode_body;
    use crate::geom::Surface;
    use crate::intersect::{SeamKind, known_seam};
    let input = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_input.body"
    ))
    .unwrap();
    let work = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_work.body"
    ))
    .unwrap();
    let e = input
        .edges()
        .find(|&e| input.edge_fins(e).count() == 2)
        .expect("the seam edge");
    let fins: Vec<_> = input.edge_fins(e).collect();
    let face = |fin| input.loops[input.fins[fin].loop_].face;
    let (ia, ib) = (face(fins[0]), face(fins[1]));
    let working = |f: FaceId| match work.by_name(input.faces[f].name) {
        Some(EntityId::Face(w)) => w,
        _ => panic!("no working face for {f:?}"),
    };
    let is_run = |f: FaceId| matches!(input.surfaces[input.faces[f].surface], Surface::Cylinder(_));
    assert!(is_run(ia) != is_run(ib), "a cylinder and a torus");
    let run = if is_run(ia) { ia } else { ib };
    let h = super::held::Held {
        edge: e,
        faces: [ia, ib],
        kind: SeamKind::Frontier,
        smooth: false,
    };
    let wr = working(run);
    let surface = work.surfaces[work.faces[wr].surface].clone();
    let rect = crate::intersect::parameter_box(&work, wr);
    let stopped = super::held::iso_stops(&input, run, &[h], &surface, rect);
    assert_ne!(stopped, rect, "the run is stopped at its seam");
    let (sheet, _) = crate::sheet::from_surface(K, &surface, stopped).unwrap();
    let sf = sheet.faces().next().unwrap();
    let torus = (&work, working(if run == ia { ib } else { ia }));
    // The pair in the input's fin order, as `seam_for` takes it.
    let (x, y) = if run == ia {
        ((&sheet, sf), torus)
    } else {
        (torus, (&sheet, sf))
    };
    let mut seam = super::body::seam_for(&input, e, x, y, SeamKind::Frontier).expect("pcurves");
    // As the stopped build marks it (plan 19.B, Decision 1).
    seam.stopped = true;
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    assert!(known_seam(x, y, &[seam], &m).is_ok());
}

/// Meets a committed cut's pair along the edges its two input faces
/// share: each held (`partly`: tangent only in places), built as the
/// re-trim builds it (`seam_for`, with `kind`), and met by `known_seam`
/// on the working pair (design 642).
fn met_along_the_cut(input: &[u8], work: &[u8], kind: crate::intersect::SeamKind, partly: bool) {
    use crate::codec::decode_body;
    use crate::intersect::known_seam;
    let input = decode_body(input).unwrap();
    let work = decode_body(work).unwrap();
    let edges: Vec<_> = input
        .edges()
        .filter(|&e| input.edge_fins(e).count() == 2)
        .collect();
    assert!(!edges.is_empty(), "the seam edges");
    let face = |fin| input.loops[input.fins[fin].loop_].face;
    let working = |f: FaceId| match work.by_name(input.faces[f].name) {
        Some(EntityId::Face(w)) => w,
        _ => panic!("no working face for {f:?}"),
    };
    let fins: Vec<_> = input.edge_fins(edges[0]).collect();
    let (wa, wb) = (working(face(fins[0])), working(face(fins[1])));
    let mut seams = Vec::new();
    for &e in &edges {
        assert!(super::held::held_tangent(&input, e));
        assert_eq!(
            matches!(crate::tweak::classify::tangent(&input, e), Ok(true)),
            !partly
        );
        let fs: Vec<_> = input.edge_fins(e).collect();
        // Each seam's pcurves in the pair's order.
        let (x, y) = if working(face(fs[0])) == wa {
            ((&work, wa), (&work, wb))
        } else {
            ((&work, wb), (&work, wa))
        };
        let mut s = super::body::seam_for(&input, e, x, y, kind).expect("pcurves");
        if x.1 != wa {
            s.pcurves.swap(0, 1);
        }
        seams.push(s);
    }
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    assert!(known_seam((&work, wa), (&work, wb), &seams, &m).is_ok());
}

/// CTC 02 with PMI's one failing pair (#658, census II): its NURBS face,
/// outside the region, against a working plane, tangent all along a
/// closed ellipse. A frontier seam, met along the edge: the NURBS face
/// keeps off the plane beside it.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ctc_02s_closed_frontier_ellipse_is_met_along_it() {
    met_along_the_cut(
        include_bytes!("../../../tests/data/nist_ctc_02_ellipse_input.body"),
        include_bytes!("../../../tests/data/nist_ctc_02_ellipse_work.body"),
        crate::intersect::SeamKind::Frontier,
        false,
    );
}

/// FTC 07's NURBS/plane pair (#652, census II pair 5): both working,
/// tangent along an ellipse only in places (`PartlySmooth`), pcurves
/// Nurbs2 and Ellipse2, a running seam (the deleted blend is round one of
/// its ends). Held, and met along the edge: the NURBS face keeps off the
/// plane (the plane's signs one way only over it in the census).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_07s_partly_smooth_ellipse_is_met_along_it() {
    met_along_the_cut(
        include_bytes!("../../../tests/data/nist_ftc_07_partly_input.body"),
        include_bytes!("../../../tests/data/nist_ftc_07_partly_work.body"),
        crate::intersect::SeamKind::Running,
        true,
    );
}

/// The bent rod's rim deleted needs its stop (design 642): without stops
/// the run, carried past the bend, meets the bend's torus uncertain;
/// with them the rung is built again with the run stopped at their seam,
/// met along it, and the rod ends square. The public delete goes the same
/// way.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_bent_rods_rim_needs_its_stop() {
    use super::{Narrow, retrim_with};
    let (rod, rim) = crate::testing::bent_rod();
    let changes = Changes {
        deleted: std::collections::BTreeSet::from([rim]),
        ..Changes::default()
    };
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let never = retrim_with(OpKey(0x19a4), &rod, &changes, Narrow::Never, &m);
    assert!(
        matches!(
            never,
            Err(crate::Error::InvalidTweak(
                crate::TweakError::Uncertain { .. }
            ))
        ),
        "{never:?}"
    );
    let (o, _) = retrim_with(OpKey(0x19a4), &rod, &changes, Narrow::AfterUncertain, &m).unwrap();
    assert_eq!(crate::check::check(&o), []);
    assert_eq!(o.faces().count(), rod.faces().count() - 1);
    let spec = crate::tweak::DeleteBlends {
        max_size: Some(0.1),
        faces: Vec::new(),
        options: Default::default(),
    };
    let (d, _) = crate::tweak::delete_blends(OpKey(0x19a4), &rod, &spec).unwrap();
    assert_eq!(d.dump_unnamed(), o.dump_unnamed());
}

fn uncertain_rung() -> super::Rung {
    super::Rung::Uncertain(
        crate::TweakError::Uncertain {
            at: Name::from_u128(1),
        }
        .into(),
    )
}

fn walked_rung() -> super::Rung {
    super::Rung::Walked(
        crate::TweakError::RegionTooSmall {
            face: Name::from_u128(2),
        }
        .into(),
    )
}

fn answers_uncertain(r: &super::Rung) -> bool {
    matches!(r, super::Rung::Done(r) if matches!(**r, Err(crate::Error::InvalidTweak(crate::TweakError::Uncertain { .. }))))
}

/// Design 669's retry: a first build's `Uncertain` at any table pair is
/// built again narrowed; one that narrows nothing leaves it; any other
/// narrowed outcome is the rung's, a failed walk or `Next` climbing.
#[test]
fn a_narrowed_rung_answers_unless_it_narrows_nothing() {
    use super::{Narrow, Rung, settle};
    let (r, narrowed) = settle(uncertain_rung(), Narrow::AfterUncertain, || Rung::Unchanged);
    assert!(answers_uncertain(&r) && !narrowed);
    let (r, narrowed) = settle(uncertain_rung(), Narrow::AfterUncertain, walked_rung);
    assert!(matches!(r, Rung::Walked(_)) && narrowed);
    let (r, narrowed) = settle(uncertain_rung(), Narrow::AfterUncertain, || {
        Rung::Next(
            crate::TweakError::HealAmbiguous {
                face: Name::from_u128(3),
            }
            .into(),
        )
    });
    assert!(matches!(r, Rung::Next(_)) && narrowed);
    let (r, narrowed) = settle(uncertain_rung(), Narrow::Never, || panic!("built narrowed"));
    assert!(answers_uncertain(&r) && !narrowed);
    let (r, narrowed) = settle(walked_rung(), Narrow::AfterUncertain, || {
        panic!("built narrowed")
    });
    assert!(matches!(r, Rung::Walked(_)) && !narrowed);
}

/// Design 669's ladder: once a rung was built narrowed, every later rung
/// is built narrowed only; first builds whose walks fail climb as before;
/// the ladder ends where the region can't grow.
#[test]
fn a_narrowed_ladder_climbs_and_stays_narrowed() {
    use super::{Build, Narrow, Rung, climb};
    use crate::TweakError;
    // Rung 0's first build refuses at a pair with no seam; its narrowed
    // walk fails; rungs 1 to 3 are built narrowed only, and walk short.
    let mut calls = Vec::new();
    let r = climb(Narrow::AfterUncertain, |rung, b| {
        calls.push((rung, b));
        Some(match (rung, b) {
            (0, Build::First) => uncertain_rung(),
            _ => walked_rung(),
        })
    });
    assert_eq!(
        calls,
        [
            (0, Build::First),
            (0, Build::Retry),
            (1, Build::Only),
            (2, Build::Only),
            (3, Build::Only)
        ]
    );
    assert!(matches!(
        r,
        Err(crate::Error::InvalidTweak(
            TweakError::RegionTooSmall { .. }
        ))
    ));
    // A retry that narrows nothing: the first `Uncertain` answers.
    let mut calls = Vec::new();
    let r = climb(Narrow::AfterUncertain, |rung, b| {
        calls.push((rung, b));
        Some(match b {
            Build::First => uncertain_rung(),
            _ => Rung::Unchanged,
        })
    });
    assert_eq!(calls, [(0, Build::First), (0, Build::Retry)]);
    assert!(matches!(
        r,
        Err(crate::Error::InvalidTweak(TweakError::Uncertain { .. }))
    ));
    // Without narrowing, rung 0's `Uncertain` answers.
    let mut calls = Vec::new();
    let r = climb(Narrow::Never, |rung, b| {
        calls.push((rung, b));
        Some(uncertain_rung())
    });
    assert_eq!(calls, [(0, Build::First)]);
    assert!(r.is_err());
    // First builds' failed walks climb, first builds all the way, until
    // the region can't grow (`None` at rung 2).
    let mut calls = Vec::new();
    let r = climb(Narrow::AfterUncertain, |rung, b| {
        calls.push((rung, b));
        (rung < 2).then(walked_rung)
    });
    assert_eq!(
        calls,
        [(0, Build::First), (1, Build::First), (2, Build::First)]
    );
    assert!(matches!(
        r,
        Err(crate::Error::InvalidTweak(
            TweakError::RegionTooSmall { .. }
        ))
    ));
}

fn built_rung() -> super::Rung {
    super::done(Ok((block(), crate::name::Journal::new())))
}

fn refused_rung() -> super::Rung {
    super::done(Err(crate::TweakError::Uncertain {
        at: Name::from_u128(4),
    }
    .into()))
}

/// An ask for room for the block's +x side.
fn asks() -> Option<super::near::Adjusts> {
    let b = block();
    Some(super::near::Adjusts::from([(
        face_of(&b, FaceRole::PlusX),
        super::near::Adjust::Room(1),
    )]))
}

/// Design 919, plan 23.B: a ladder within a gap. While the gap lasts it
/// climbs as `climb` does. Once it is spent no build starts, the build
/// that spent it is discarded unless it built, and the ladder answers
/// the last rung that finished, or `fallback` if none did.
#[test]
fn a_ladder_stops_at_its_gap_with_its_last_finished_rungs_cause() {
    use super::{Build, Narrow, Rung, climb, climb_within};
    use std::cell::Cell;
    let walked = |n: u128| {
        Rung::Walked(
            crate::TweakError::RegionTooSmall {
                face: Name::from_u128(n),
            }
            .into(),
        )
    };
    let capped = || {
        super::done(Err(crate::TweakError::Uncertain {
            at: Name::from_u128(7),
        }
        .into()))
    };
    let fallback = || -> crate::Error {
        crate::TweakError::Uncertain {
            at: Name::from_u128(99),
        }
        .into()
    };
    let at = |r: &Result<(Body, crate::name::Journal), crate::Error>| match r {
        Err(crate::Error::InvalidTweak(
            crate::TweakError::RegionTooSmall { face } | crate::TweakError::Uncertain { at: face },
        )) => face.to_u128(),
        other => panic!("{:?}", other.as_ref().map(|_| ())),
    };
    // Spent during rung 2's build: rung 2's answer (a capped Uncertain)
    // is discarded, rung 3 never starts, rung 1's cause answers.
    let spent = Cell::new(false);
    let mut calls = Vec::new();
    let r = climb_within(
        Narrow::AfterUncertain,
        &|| spent.get(),
        fallback,
        |rung, b| {
            calls.push((rung, b));
            if rung == 2 {
                spent.set(true);
                return Some(capped());
            }
            Some(walked(10 + rung as u128))
        },
    );
    assert_eq!(
        calls,
        [(0, Build::First), (1, Build::First), (2, Build::First)]
    );
    assert_eq!(at(&r), 11);
    // Spent in rung 0's first build: nothing finished, `fallback`.
    let spent = Cell::new(false);
    let r = climb_within(Narrow::AfterUncertain, &|| spent.get(), fallback, |_, _| {
        spent.set(true);
        Some(capped())
    });
    assert_eq!(at(&r), 99);
    // A build that builds as it spends the gap answers.
    let spent = Cell::new(false);
    let r = climb_within(
        Narrow::AfterUncertain,
        &|| spent.get(),
        fallback,
        |rung, _| {
            if rung == 1 {
                spent.set(true);
                return Some(built_rung());
            }
            Some(walked(10))
        },
    );
    assert!(r.is_ok());
    // A narrowed retry after a first build that spent the gap never runs.
    let spent = Cell::new(false);
    let mut calls = Vec::new();
    let r = climb_within(
        Narrow::AfterUncertain,
        &|| spent.get(),
        fallback,
        |rung, b| {
            calls.push((rung, b));
            if rung == 1 {
                spent.set(true);
                return Some(uncertain_rung());
            }
            Some(walked(10))
        },
    );
    assert_eq!(calls, [(0, Build::First), (1, Build::First)]);
    assert_eq!(at(&r), 10);
    // A narrowed retry that spends the gap is discarded too, and so is a
    // narrowed-only rung's build: nothing finished, `fallback`.
    let spent = Cell::new(false);
    let r = climb_within(Narrow::AfterUncertain, &|| spent.get(), fallback, |_, b| {
        if b == Build::Retry {
            spent.set(true);
            return Some(walked(30));
        }
        Some(uncertain_rung())
    });
    assert_eq!(at(&r), 99);
    // Spent before the ladder starts: no build at all.
    let r = climb_within(Narrow::AfterUncertain, &|| true, fallback, |_, _| {
        panic!("built past the gap")
    });
    assert_eq!(at(&r), 99);
    // Never spent: as `climb`, call for call and answer for answer.
    let script = |rung: usize, b: Build| {
        Some(match (rung, b) {
            (0, Build::First) => uncertain_rung(),
            _ => walked(20 + rung as u128),
        })
    };
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let x = climb(Narrow::AfterUncertain, |r, w| {
        a.push((r, w));
        script(r, w)
    });
    let y = climb_within(Narrow::AfterUncertain, &|| false, fallback, |r, w| {
        b.push((r, w));
        script(r, w)
    });
    assert_eq!(a, b);
    assert_eq!(at(&x), at(&y));
}

/// Plan 23.B: a re-trim within a small gap. The block raised 0.2 over
/// the whole body: within a gap of every unit it spends it builds, as
/// outside one, bit for bit; within one unit it refuses `Uncertain` at
/// the face given, having finished no rung.
#[test]
fn a_retrim_within_its_gap_builds_and_past_it_refuses_at_the_least_face() {
    use super::{Narrow, retrim_gap, retrim_with};
    let b = block();
    let changes = raised(&b, 0.2);
    let w = crate::work::Work::unlimited();
    let m = crate::work::Meter::new(&w);
    let (o, j) = retrim_with(K, &b, &changes, Narrow::AfterUncertain, &m).unwrap();
    let all = m.spent();
    let least = Name::from_u128(5);
    let w = crate::work::Work::unlimited();
    let m = crate::work::Meter::new(&w);
    let (o2, j2) = retrim_gap(K, &b, &changes, least, all, &m).unwrap();
    assert_eq!(o.dump(), o2.dump());
    assert_eq!(j.events(), j2.events());
    assert_eq!(m.spent(), all);
    let w = crate::work::Work::unlimited();
    let m = crate::work::Meter::new(&w);
    let r = retrim_gap(K, &b, &changes, least, 1, &m);
    assert_eq!(
        r.map(|_| ()).unwrap_err(),
        crate::TweakError::Uncertain { at: least }.into()
    );
}

/// Plan 23.B: a narrowed rung past its gap starts no more builds. The
/// raised block with its +y side forced pinned (23.A's wrong pin): its
/// narrowed build walks short and asks room. With the gap spent after
/// that build, no adjusted build runs and the rung answers `Unchanged`
/// (which `climb_within` discards); never spent, it answers as before.
#[test]
fn a_narrowed_rung_past_its_gap_starts_no_more_builds() {
    use super::{Build, Rung, narrowed_rung};
    use std::cell::Cell;
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    let forced = BTreeSet::from([face_of(&b, FaceRole::PlusY)]);
    // The gap is spent once the first build has run: `spent` is asked
    // before it (false), then before the adjusted build (true).
    let asked = Cell::new(0);
    let spent = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    let w = crate::work::Work::unlimited();
    let m = crate::work::Meter::new(&w);
    let r = narrowed_rung(
        K,
        &b,
        &changes,
        &whole,
        &bx,
        2,
        Build::Only,
        Some(&forced),
        &spent,
        &m,
    );
    assert!(matches!(r, Rung::Unchanged), "{}", what(&r));
    let one = m.spent();
    // Never spent: the adjusted builds run, and cost more.
    let w = crate::work::Work::unlimited();
    let m = crate::work::Meter::new(&w);
    let r = narrowed_rung(
        K,
        &b,
        &changes,
        &whole,
        &bx,
        2,
        Build::Only,
        Some(&forced),
        &|| false,
        &m,
    );
    assert!(matches!(r, Rung::Walked(_)), "{}", what(&r));
    assert!(m.spent() > one, "{} against {one}", m.spent());
}

/// Design 724's adjusted builds: a narrowed build that asks nothing
/// answers alone; one that asks is built again with what it asks; the
/// first adjusted build that builds answers; at most `ADJUSTS` are made;
/// a stopped meter answers at once; where none builds, the first answer
/// stands.
#[test]
fn adjusted_builds_answer_only_when_they_build() {
    use super::near::Adjusts;
    use super::{ADJUSTS, Rung, adjusting};
    let never = |_: &Adjusts| -> (Rung, Option<Adjusts>) { panic!("built again") };
    let r = adjusting((walked_rung(), None), &|| false, never);
    assert!(matches!(r, Rung::Walked(_)));
    let mut n = 0;
    let r = adjusting((walked_rung(), asks()), &|| false, |a: &Adjusts| {
        assert_eq!(Some(a.clone()), asks());
        n += 1;
        (built_rung(), None)
    });
    assert!(matches!(&r, Rung::Done(d) if d.is_ok()) && n == 1);
    let mut n = 0;
    let r = adjusting((walked_rung(), asks()), &|| false, |_: &Adjusts| {
        n += 1;
        (refused_rung(), asks())
    });
    assert!(matches!(r, Rung::Walked(_)), "the first answer stands");
    assert_eq!(n, ADJUSTS);
    let mut n = 0;
    let r = adjusting((walked_rung(), asks()), &|| false, |_: &Adjusts| {
        n += 1;
        (walked_rung(), None)
    });
    assert!(matches!(r, Rung::Walked(_)) && n == 1);
    let r = adjusting((walked_rung(), asks()), &|| true, |_: &Adjusts| {
        (super::done(Err(crate::Error::Cancelled)), asks())
    });
    assert!(matches!(&r, Rung::Done(d) if matches!(**d, Err(crate::Error::Cancelled))));
}

/// An ask that releases the block's bottom, on top of `asks()`'s room.
fn releases() -> Option<super::near::Adjusts> {
    let b = block();
    let mut a = asks().unwrap();
    a.insert(face_of(&b, FaceRole::MinusZ), super::near::Adjust::Released);
    Some(a)
}

/// Design 990, plan 24.B: only a narrowed build that releases nothing
/// holds pins whole. A first build has no pins, and a released build
/// still `Ambiguous` refuses as before (Decision 8): it is never walked
/// again whole, whatever room it was also given.
#[test]
fn a_released_build_is_never_walked_again_whole() {
    use super::{Build, holds_pins_whole};
    let none = super::near::Adjusts::new();
    assert!(!holds_pins_whole(Build::First, &none));
    assert!(holds_pins_whole(Build::Retry, &none));
    assert!(holds_pins_whole(Build::Only, &none));
    assert!(holds_pins_whole(Build::Retry, &asks().unwrap()));
    assert!(!holds_pins_whole(Build::Retry, &releases().unwrap()));
    assert!(!holds_pins_whole(Build::Only, &releases().unwrap()));
}

/// Plan 24.D: the held seams a result past the tolerance cap names. A
/// held seam whose edge, or one of whose vertices, is past the cap in the
/// result is named; one within it isn't; an edge past the cap that isn't
/// held never is.
#[test]
fn the_held_seams_past_the_cap_are_named_by_the_result() {
    use super::held::{Held, past_cap_seams};
    use crate::intersect::SeamKind;
    use crate::tol::Tolerance;
    use std::collections::BTreeSet;
    let b = block();
    let edges: Vec<crate::topo::EdgeId> = b.edges().collect();
    let held_of = |e: crate::topo::EdgeId| {
        let fs: Vec<FaceId> = b
            .edge_fins(e)
            .map(|fin| b.loops[b.fins[fin].loop_].face)
            .collect();
        Held {
            edge: e,
            faces: [fs[0], fs[1]],
            kind: SeamKind::Fixed,
            smooth: false,
        }
    };
    let (e0, e1, e2) = (edges[0], edges[1], edges[2]);
    let held = vec![held_of(e0), held_of(e1)];
    let past = Tolerance::new(2.0 * crate::tol::TOLERANCE_CAP).unwrap();
    // Nothing past the cap: nothing named.
    assert!(past_cap_seams(&b, &held, &b).is_empty());
    // Held e0 past the cap: named. Unheld e2 past it: not.
    let mut out = b.clone();
    out.edges[e0].tolerance = past;
    out.edges[e2].tolerance = past;
    assert_eq!(past_cap_seams(&b, &held, &out), BTreeSet::from([e0]));
    // Held e1's start vertex past the cap names e1, and only held seams
    // that vertex bounds.
    let mut out = b.clone();
    let v = b.edges[e1].start;
    out.vertices[v].tolerance = past;
    let named = past_cap_seams(&b, &held, &out);
    assert!(named.contains(&e1));
    for e in &named {
        let x = &b.edges[*e];
        assert!(x.start == v || x.end == v);
    }
}

/// Plan 24.D: the cap retries only from a build that capped no seam, and
/// only with some held seam to cap; a capped build refused again
/// answers.
#[test]
fn the_cap_retries_once_and_only_with_seams_to_cap() {
    use super::capped_retry;
    use std::collections::BTreeSet;
    let b = block();
    let e: Vec<crate::topo::EdgeId> = b.edges().collect();
    let none = BTreeSet::new();
    let some = BTreeSet::from([e[0]]);
    assert_eq!(capped_retry(&none, some.clone()), Some(some.clone()));
    assert_eq!(capped_retry(&none, BTreeSet::new()), None);
    assert_eq!(capped_retry(&some, BTreeSet::from([e[1]])), None);
    assert_eq!(capped_retry(&some, some.clone()), None);
}

/// Design 919, plan 23.A: released builds have their own budget, apart
/// from `ADJUSTS`. An ask releasing a face is built; one that builds
/// answers; at most `RELEASES` are made, after any number of room builds
/// up to `ADJUSTS`; where none builds, the first answer stands; a stopped
/// meter answers at once.
#[test]
fn released_builds_have_their_own_budget() {
    use super::near::{Adjust, Adjusts, released};
    use super::{ADJUSTS, RELEASES, Rung, adjusting};
    // A release asked first is built, and answers when it builds.
    let mut n = 0;
    let r = adjusting((walked_rung(), releases()), &|| false, |a: &Adjusts| {
        assert_eq!(Some(a.clone()), releases());
        n += 1;
        (built_rung(), None)
    });
    assert!(matches!(&r, Rung::Done(d) if d.is_ok()) && n == 1);
    // Room until `ADJUSTS`, then releases until `RELEASES`, each failing:
    // every build is made, and the first answer stands.
    let b = block();
    let (mut rooms, mut frees) = (0, 0);
    let r = adjusting((walked_rung(), asks()), &|| false, |a: &Adjusts| {
        let k = released(a).len();
        if k == 0 {
            rooms += 1;
        } else {
            frees += 1;
        }
        // Room again until `ADJUSTS` rooms, then one more face released each time.
        let mut next = a.clone();
        if rooms < ADJUSTS {
            next.insert(face_of(&b, FaceRole::PlusX), Adjust::Room(rooms as u32 + 1));
        } else {
            let more = [
                FaceRole::MinusZ,
                FaceRole::MinusX,
                FaceRole::PlusY,
                FaceRole::MinusY,
            ];
            next.insert(face_of(&b, more[k]), Adjust::Released);
        }
        (refused_rung(), Some(next))
    });
    assert!(matches!(r, Rung::Walked(_)), "the first answer stands");
    assert_eq!((rooms, frees), (ADJUSTS, RELEASES));
    // Releases first spend none of `ADJUSTS`: room asked after a release is still built.
    let (mut rooms, mut frees) = (0, 0);
    let r = adjusting((walked_rung(), releases()), &|| false, |a: &Adjusts| {
        if released(a).len() == 1 && frees == 0 {
            frees += 1;
            let mut next = a.clone();
            next.insert(face_of(&b, FaceRole::PlusX), Adjust::Room(2));
            return (refused_rung(), Some(next));
        }
        rooms += 1;
        (built_rung(), None)
    });
    assert!(matches!(&r, Rung::Done(d) if d.is_ok()));
    assert_eq!((rooms, frees), (1, 1));
    // A stopped meter answers at once.
    let r = adjusting((walked_rung(), releases()), &|| true, |_: &Adjusts| {
        (super::done(Err(crate::Error::Cancelled)), releases())
    });
    assert!(matches!(&r, Rung::Done(d) if matches!(**d, Err(crate::Error::Cancelled))));
}

/// Design 919, plan 23.A (Decision 1): a failure lies at the failing
/// piece's own face where that is pinned; else at every pinned face one
/// of its arcs bounds or lies in; else at none.
#[test]
fn a_failure_lies_at_its_pieces_pin_or_the_pins_its_arcs_lie_on() {
    use super::pins_at;
    use crate::topo::Id;
    use std::collections::BTreeSet;
    let f = |i: usize| <FaceId as Id>::from_index(i);
    let pinned = BTreeSet::from([f(1), f(2)]);
    assert_eq!(pins_at(&pinned, f(1), [f(2), f(3)]), BTreeSet::from([f(1)]));
    assert_eq!(
        pins_at(&pinned, f(3), [f(3), f(2), f(4), f(2)]),
        BTreeSet::from([f(2)])
    );
    assert_eq!(
        pins_at(&pinned, f(3), [f(2), f(1)]),
        BTreeSet::from([f(1), f(2)])
    );
    assert!(pins_at(&pinned, f(3), [f(4), f(3)]).is_empty());
    assert!(pins_at(&BTreeSet::new(), f(1), [f(1)]).is_empty());
}

/// Design 919, plan 23.A: only a narrowed build whose walk failed `Open`,
/// `Ambiguous` or `Clipped` at a pin asks its release, by its input face,
/// keeping what the build had; a first build, a halt, or no pin asks
/// nothing.
#[test]
fn only_a_narrowed_walk_failing_at_a_pin_asks_its_release() {
    use super::walk::WalkError;
    use super::{Build, ask_release, near};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    let bottom = face_of(&b, FaceRole::MinusZ);
    let pins = BTreeSet::from([bottom]);
    let rest = whole.without(&b, &pins);
    let ws: BTreeMap<FaceId, super::working::Working> = rest
        .faces
        .iter()
        .map(|&f| {
            let w = super::working::working(
                &b,
                f,
                changes.surface.get(&f),
                b.faces[f].sense,
                true,
                &bx,
            );
            (f, w.unwrap())
        })
        .collect();
    // unmetered: a unit test.
    let w = super::body::work_body(K, &b, &rest, &ws, &crate::work::Meter::free())
        .unwrap()
        .pinning(&pins);
    let pin = *w.pinned.iter().next().expect("the bottom, pinned");
    assert_eq!(w.origin[&pin], bottom);
    let at = BTreeSet::from([pin]);
    let had = near::Adjusts::from([(face_of(&b, FaceRole::PlusX), near::Adjust::Room(2))]);
    let mut want = had.clone();
    want.insert(bottom, near::Adjust::Released);
    for e in [
        WalkError::Open { piece: 0 },
        WalkError::Ambiguous { piece: 0 },
        WalkError::Clipped { piece: 0 },
    ] {
        for which in [Build::Retry, Build::Only] {
            assert_eq!(
                ask_release(&w, e, &at, which, &had),
                Some(want.clone()),
                "{e:?} {which:?}"
            );
        }
        assert_eq!(ask_release(&w, e, &at, Build::First, &had), None, "{e:?}");
        assert_eq!(
            ask_release(&w, e, &BTreeSet::new(), Build::Only, &had),
            None,
            "{e:?}"
        );
    }
    assert_eq!(
        ask_release(&w, WalkError::Halted { piece: 0 }, &at, Build::Only, &had),
        None
    );
}

/// Design 724: only a narrowed build's clip asks room, for the input faces
/// of the face clipped and of the faces whose clipped sides it reached,
/// those working and not fixed.
#[test]
fn only_a_narrowed_clip_at_a_carried_face_asks_room() {
    use super::walk::WalkError;
    use super::{Build, ask_room, near};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.1);
    let changed = changes.motion.keys().copied().collect();
    let region = super::region::region(&b, &changed);
    let bx = super::body::region_box(&b, &region, super::reach(&b, &changes));
    let ws: BTreeMap<FaceId, super::working::Working> = region
        .faces
        .iter()
        .map(|&f| {
            let w = super::working::working(
                &b,
                f,
                changes.surface.get(&f),
                b.faces[f].sense,
                true,
                &bx,
            );
            (f, w.unwrap())
        })
        .collect();
    // unmetered: a unit test.
    let mut w = super::body::work_body(K, &b, &region, &ws, &crate::work::Meter::free()).unwrap();
    let wf = *w.working.iter().next().unwrap();
    let input = w.origin[&wf];
    let clip = WalkError::Clipped { piece: 0 };
    let give = |c: &BTreeSet<FaceId>| Some(c.iter().map(|&i| (i, near::Adjust::Room(1))).collect());
    let one = |i: FaceId| Some(near::Adjusts::from([(i, near::Adjust::Room(1))]));
    let none = BTreeSet::new();
    assert_eq!(
        ask_room(&w, clip, wf, &none, Build::Retry, give),
        one(input)
    );
    assert_eq!(ask_room(&w, clip, wf, &none, Build::Only, give), one(input));
    assert_eq!(ask_room(&w, clip, wf, &none, Build::First, give), None);
    for e in [
        WalkError::Open { piece: 0 },
        WalkError::Ambiguous { piece: 0 },
        WalkError::Halted { piece: 0 },
    ] {
        assert_eq!(ask_room(&w, e, wf, &none, Build::Only, give), None, "{e:?}");
    }
    let outside = w
        .body
        .faces()
        .find(|g| !w.working.contains(g))
        .expect("the bottom, outside");
    assert_eq!(ask_room(&w, clip, outside, &none, Build::Only, give), None);
    // A piece of an outside face that reached a working face's clipped
    // side asks room for that face (NIST STC 10's coplanar planes).
    let owners = BTreeSet::from([wf]);
    assert_eq!(
        ask_room(&w, clip, outside, &owners, Build::Only, give),
        one(input)
    );
    assert_eq!(
        ask_room(&w, clip, outside, &owners, Build::First, give),
        None
    );
    let other = *w.working.iter().nth(1).unwrap();
    let both = BTreeSet::from([w.origin[&wf], w.origin[&other]]);
    assert_eq!(
        ask_room(&w, clip, other, &owners, Build::Only, give),
        give(&both)
    );
    w.fixed.insert(wf);
    assert_eq!(
        ask_room(&w, clip, wf, &none, Build::Only, give),
        None,
        "a fixed face gets no room"
    );
}

/// Design 724, plan 22.B: only a narrowed build's `Uncertain` at a
/// working face and a pin whose input faces share no vertex and no edge
/// asks a cut, for the working face's input face, in either order.
#[test]
fn only_a_narrowed_uncertain_at_a_pin_it_shares_nothing_with_asks_a_cut() {
    use super::{Build, ask_off_pin, near};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    let (top, bottom, side) = (
        face_of(&b, FaceRole::PlusZ),
        face_of(&b, FaceRole::MinusZ),
        face_of(&b, FaceRole::PlusX),
    );
    let pins = BTreeSet::from([bottom]);
    let rest = whole.without(&b, &pins);
    let ws: BTreeMap<FaceId, super::working::Working> = rest
        .faces
        .iter()
        .map(|&f| {
            let w = super::working::working(
                &b,
                f,
                changes.surface.get(&f),
                b.faces[f].sense,
                true,
                &bx,
            );
            (f, w.unwrap())
        })
        .collect();
    // unmetered: a unit test.
    let w = super::body::work_body(K, &b, &rest, &ws, &crate::work::Meter::free())
        .unwrap()
        .pinning(&pins);
    let back: BTreeMap<FaceId, FaceId> = w.origin.iter().map(|(&wf, &i)| (i, wf)).collect();
    let (wt, wb, wside) = (back[&top], back[&bottom], back[&side]);
    assert!(w.working.contains(&wt) && w.working.contains(&wside));
    assert!(w.pinned.contains(&wb));
    let mark = |wf: FaceId, pf: FaceId| {
        assert!(w.working.contains(&wf) && w.pinned.contains(&pf));
        Some(near::Adjusts::from([(
            w.origin[&wf],
            near::Adjust::off(&bx),
        )]))
    };
    let want = Some(near::Adjusts::from([(top, near::Adjust::off(&bx))]));
    // The raised top shares nothing with the bottom.
    assert_eq!(ask_off_pin(&b, &w, wt, wb, Build::Only, mark), want);
    assert_eq!(ask_off_pin(&b, &w, wb, wt, Build::Retry, mark), want);
    assert_eq!(ask_off_pin(&b, &w, wt, wb, Build::First, mark), None);
    // The side shares an edge with the bottom.
    assert_eq!(ask_off_pin(&b, &w, wside, wb, Build::Only, mark), None);
    // Two working faces.
    assert_eq!(ask_off_pin(&b, &w, wt, wside, Build::Only, mark), None);
}

/// 22.B's review: the cut a narrowed build's `Uncertain` asks (`off_pin`)
/// on a real working body. The block's top raised 0.5 over the whole body
/// (rung 2, the bottom pinned): the top's near box, grown by that reach,
/// runs below the bottom, which it shares nothing with. The cut is
/// `cut_short` of the near box as `adjusts` leave it, the top's sheet in
/// the working body, its own box, the bottom's box and the pair's summed
/// tolerances; asked again with that cut, nothing is left to cut (the
/// near box as cut already ends short of the bottom); and the rung built
/// with it builds the taller box.
#[test]
fn a_pins_cut_is_its_near_box_as_adjusted_cut_short_of_it() {
    use super::near::{self, Adjust, Adjusts};
    use super::{Build, Rung, attempt_adjusted, off_pin};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.5);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    let (top, bottom) = (face_of(&b, FaceRole::PlusZ), face_of(&b, FaceRole::MinusZ));
    let pins = BTreeSet::from([bottom]);
    let rest = whole.without(&b, &pins);
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    // The working faces as a narrowed build carries them: over their near
    // boxes.
    let ws: BTreeMap<FaceId, super::working::Working> = rest
        .faces
        .iter()
        .map(|&f| {
            let n = near::near_box(&b, &changes, &whole, f, &bx, 2);
            let w =
                super::working::working(&b, f, changes.surface.get(&f), b.faces[f].sense, true, &n);
            (f, w.unwrap())
        })
        .collect();
    let w = super::body::work_body(K, &b, &rest, &ws, &m)
        .unwrap()
        .pinning(&pins);
    let back: BTreeMap<FaceId, FaceId> = w.origin.iter().map(|(&wf, &i)| (i, wf)).collect();
    let (wt, wb) = (back[&top], back[&bottom]);
    // The faces the build carries, as `attempt_adjusted` has them.
    let carried: BTreeSet<FaceId> = ws.keys().copied().collect();
    let now = near::near_box(&b, &changes, &whole, top, &bx, 2);
    let sheet = crate::intersect::face_box(&w.body, wt);
    let own = near::own_box(&b, &whole, top);
    let pin = crate::intersect::face_box(&w.body, wb);
    assert!(now.intersects(&pin), "{now:?} apart from {pin:?}");
    let gap = crate::intersect::max_tolerance((&w.body, wt))
        + crate::intersect::max_tolerance((&w.body, wb));
    let cut = near::cut_short(&now, &sheet, &own, &pin, gap).expect("a side to cut");
    let once = off_pin(
        &b,
        &changes,
        &whole,
        &bx,
        2,
        &w,
        &Adjusts::new(),
        &carried,
        wt,
        wb,
    );
    assert_eq!(once, Some(Adjusts::from([(top, Adjust::off(&cut))])));
    let once = once.unwrap();
    // The cut ends above the bottom by the gap; the top's own box stays.
    assert_eq!(cut.min().z, pin.max().z + gap);
    assert!(cut.max().z >= own.max().z && cut.min().z <= own.min().z);
    // Asked again from the cut, nothing is left to cut; from the uncut
    // near box (`adjusts` ignored) the same cut would be asked again.
    assert_eq!(
        off_pin(&b, &changes, &whole, &bx, 2, &w, &once, &carried, wt, wb),
        None
    );
    // A face given room is never kept off (one way only).
    let roomy = Adjusts::from([(top, Adjust::Room(1))]);
    assert_eq!(
        off_pin(&b, &changes, &whole, &bx, 2, &w, &roomy, &carried, wt, wb),
        None
    );
    let mut ask = None;
    let r = attempt_adjusted(
        K,
        &b,
        &changes,
        &whole,
        &bx,
        2,
        Build::Only,
        None,
        &once,
        &mut ask,
        &m,
    );
    assert!(matches!(&r, Rung::Done(d) if d.is_ok()), "{}", what(&r));
}

/// A rung's outcome, for messages.
fn what(r: &super::Rung) -> String {
    match r {
        super::Rung::Done(d) => format!("done: {:?}", d.as_ref().as_ref().map(|_| ())),
        super::Rung::Next(e) => format!("next: {e:?}"),
        super::Rung::Walked(e) => format!("walked: {e:?}"),
        super::Rung::Uncertain(e) => format!("uncertain: {e:?}"),
        super::Rung::Unchanged => "unchanged".into(),
    }
}

/// Design 724: a face kept off a pin has less sheet, and where the
/// result needs the part cut away, the walk fails: a wrong cut gives a
/// refusal, never a wrong body. The block's top raised 0.2 over the whole
/// body (rung 2, the bottom pinned): its +x side, cut off at z = 0.3,
/// can't reach the new top. Uncut, the same build builds the taller box.
/// No adjusted build would give that side room: it is kept off.
#[test]
fn a_cut_that_takes_what_the_result_needs_fails_its_walk() {
    use super::near::{Adjust, Adjusts};
    use super::{Build, Rung, attempt_adjusted};
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    let side = face_of(&b, FaceRole::PlusX);
    let n = super::near::near_box(&b, &changes, &whole, side, &bx, 2);
    let (l, h) = (n.min(), n.max());
    let cut = crate::geom::Box3::new(l, crate::geom::Point3::new(h.x, h.y, 0.3));
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let build = |adjusts: &Adjusts| {
        let mut ask = None;
        let r = attempt_adjusted(
            K,
            &b,
            &changes,
            &whole,
            &bx,
            2,
            Build::Only,
            None,
            adjusts,
            &mut ask,
            &m,
        );
        (r, ask)
    };
    let (r, ask) = build(&Adjusts::from([(side, Adjust::off(&cut))]));
    assert!(matches!(r, Rung::Walked(_) | Rung::Next(_)), "{}", what(&r));
    assert!(
        ask.as_ref()
            .is_none_or(|a| !matches!(a.get(&side), Some(Adjust::Room(_)))),
        "room for a face kept off: {ask:?}"
    );
    let (r, _) = build(&Adjusts::new());
    assert!(matches!(&r, Rung::Done(d) if d.is_ok()), "{}", what(&r));
}

/// Plan 22.B: a block 1 × 0.1 × 0.4 with a slot 0.2 wide and 0.01 deep
/// across its top (x from 0.4 to 0.6, through both y sides), so its top
/// is two coplanar strips sharing no vertex, as NIST STC 10's planes
/// `a7b86e65` and `ccab7076` are. Returns the body, the strips (x < 0.4,
/// then x > 0.6) and the slot's two walls and floor.
fn two_strips() -> (Body, [FaceId; 2], std::collections::BTreeSet<FaceId>) {
    let (b, _) = primitive::block(OpKey(0x22b0), 1.0, 0.1, 0.4, &Rigid::IDENTITY).unwrap();
    let (slot, _) = primitive::block(OpKey(0x22b1), 0.2, 0.12, 0.02, &Rigid::IDENTITY).unwrap();
    let (s, _) = boolean(
        OpKey(0x22b2),
        BooleanOp::Subtract,
        &b,
        &[Tool {
            key: ToolKey(1),
            body: &slot,
            place: Rigid::translation(Vector3::new(0.4, -0.01, 0.39)),
        }],
    )
    .unwrap();
    let fb = |f: FaceId| crate::intersect::face_box(&s, f);
    let flat = |f: FaceId, z: f64| {
        let x = fb(f);
        (x.min().z - z).abs() < 1e-9 && (x.max().z - z).abs() < 1e-9
    };
    let left = s
        .faces()
        .find(|&f| flat(f, 0.4) && fb(f).max().x < 0.41)
        .expect("the left strip");
    let right = s
        .faces()
        .find(|&f| flat(f, 0.4) && fb(f).min().x > 0.59)
        .expect("the right strip");
    let slot = s
        .faces()
        .filter(|&f| {
            let x = fb(f);
            x.min().x > 0.399 && x.max().x < 0.601 && x.min().z > 0.389
        })
        .collect();
    (s, [left, right], slot)
}

/// 22.A's review: the clip owners, on a real walk. The two strips with
/// their slot deleted, built narrowed: one strip's piece reaches the
/// other's clipped side (coplanar sheets, as in NIST STC 10). The strips
/// share no vertex, so only the owners could name the other strip in the
/// ask, and the ask names it. Rung 0 (the region and its box), where
/// census VII (plan 22.B, Task 1) found the first such clip; every rung
/// clips the same way.
#[test]
fn a_clips_owners_name_the_face_whose_side_was_reached() {
    use super::near::Adjusts;
    use super::{Build, Rung, attempt_adjusted};
    let (b, strips, slot) = two_strips();
    assert_eq!(slot.len(), 3, "two walls and a floor");
    let changes = Changes {
        deleted: slot.clone(),
        ..Changes::default()
    };
    let region = super::region::region(&b, &slot);
    assert!(strips.iter().all(|f| region.faces.contains(f)));
    let bx = super::body::region_box(&b, &region, super::reach(&b, &changes));
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let mut ask = None;
    let r = attempt_adjusted(
        K,
        &b,
        &changes,
        &region,
        &bx,
        0,
        Build::Only,
        None,
        &Adjusts::new(),
        &mut ask,
        &m,
    );
    let Rung::Walked(crate::Error::InvalidTweak(crate::TweakError::RegionTooSmall { face })) = r
    else {
        panic!("not clipped: {}", what(&r));
    };
    let f = strips
        .into_iter()
        .find(|&s| b.faces[s].name == face)
        .expect("clipped at a strip");
    let other = strips.into_iter().find(|&s| s != f).unwrap();
    assert!(
        super::region::face_vertices(&b, f).is_disjoint(&super::region::face_vertices(&b, other)),
        "the strips share a vertex"
    );
    let ask = ask.expect("room asked");
    assert!(
        ask.contains_key(&other),
        "the owners missed the other strip: {ask:?}"
    );
}

/// FNV-1a of `b`'s `dump_unnamed` (as `ryukei-testkit`'s `fnv`, which the
/// crate can't depend on).
fn free_hash(b: &Body) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &x in b.dump_unnamed().as_bytes() {
        h ^= u64::from(x);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The bent rod's rim deleted with stops, as plan 19.A built it.
const BENT_ROD_DELETED_HASH: u64 = 0xcd93_79f0_14d0_8ffc;

/// A plane stop goes only where no iso stop did (plan 19.B, Decision 3):
/// the bent rod's run, stopped by its iso stop, takes no plane stop, and
/// its rim's delete builds as 19.A's did, bit for bit.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn an_iso_stopped_run_takes_no_plane_stop() {
    use super::{Narrow, retrim_with};
    let (rod, rim) = crate::testing::bent_rod();
    let changes = Changes {
        deleted: std::collections::BTreeSet::from([rim]),
        ..Changes::default()
    };
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let (o, _) = retrim_with(OpKey(0x19a4), &rod, &changes, Narrow::AfterUncertain, &m).unwrap();
    // `held_seams`' golden pins the same body; here, its hash.
    assert_eq!(
        free_hash(&o),
        BENT_ROD_DELETED_HASH,
        "the bent rod's delete moved: {:#x}",
        free_hash(&o)
    );
}

/// A body whose first build settles is the same with stops allowed and
/// without (question 916): 18.C's rounded block, its top raised so the
/// round runs on past its moved end. Its first build builds, so `settle`
/// never runs the stopped build here and no plane stop is taken; plane
/// stops at running seams are covered by `held`'s `RUNNING_PLANE_STOPS`
/// and stop-plane tests and by 19.A's
/// `a_stopped_rung_answers_only_where_its_walk_closes`. A body whose first
/// build refuses at a running seam is still wanted for a test of its own.
#[test]
fn a_body_that_builds_is_the_same_with_stops_allowed() {
    use super::{Narrow, retrim_with};
    use crate::blend::{BlendKind, EdgeBlend, blend};
    let b0 = block();
    let (px, py) = (face_of(&b0, FaceRole::PlusX), face_of(&b0, FaceRole::PlusY));
    let edge = b0
        .edges()
        .find(|&e| {
            let fs: Vec<FaceId> = b0
                .edge_fins(e)
                .map(|fin| b0.loops[b0.fins[fin].loop_].face)
                .collect();
            fs.contains(&px) && fs.contains(&py)
        })
        .unwrap();
    let (b, _) = blend(
        K,
        &b0,
        &[EdgeBlend {
            edge: b0.edges[edge].name,
            kind: BlendKind::Fillet { radius: 0.1 },
        }],
    )
    .unwrap();
    let changes = raised(&b, 0.2);
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let never =
        retrim_with(OpKey(0x19b8), &b, &changes, Narrow::Never, &m).map(|(o, _)| o.dump_unnamed());
    let after = retrim_with(OpKey(0x19b8), &b, &changes, Narrow::AfterUncertain, &m)
        .map(|(o, _)| o.dump_unnamed());
    assert_eq!(format!("{never:?}"), format!("{after:?}"));
}

/// Design 669: a retry that narrows nothing is never built, and a rung
/// built narrowed only, where nothing narrows, is its first build to the
/// bit. The block's top raised: no held seam, no straddling face.
#[test]
fn a_retry_that_narrows_nothing_is_never_built() {
    use super::{Build, Rung, attempt};
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes
        .motion
        .keys()
        .chain(&changes.deleted)
        .copied()
        .collect();
    let region = super::region::region(&b, &changed);
    let bx = super::body::region_box(&b, &region, super::reach(&b, &changes));
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    assert!(matches!(
        attempt(K, &b, &changes, &region, &bx, 0, Build::Retry, &m),
        Rung::Unchanged
    ));
    let dump = |r: Rung| match r {
        Rung::Done(r) => r.ok().map(|(o, _)| o.dump_unnamed()),
        _ => None,
    };
    let first = dump(attempt(K, &b, &changes, &region, &bx, 0, Build::First, &m));
    assert!(first.is_some(), "the raised block builds");
    assert_eq!(
        dump(attempt(K, &b, &changes, &region, &bx, 0, Build::Only, &m)),
        first
    );
}

/// FTC 07's quarter run (#652; census III): its pcurves straddle the
/// period's seam (one side stored at u = 5.5065, the other at 0.7767, its
/// rims over [-0.7767, 0.7767]), so read plainly it spans nearly the
/// whole turn, and round the circle (design 669) it is its rims' arc,
/// just under a quarter (89°), starting at the side moved a period down.
#[test]
fn ftc_07s_run_is_a_quarter_round_the_circle() {
    use crate::codec::decode_body;
    use crate::geom::Surface;
    use core::f64::consts::{PI, TAU};
    let input = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_input.body"
    ))
    .unwrap();
    let run = input
        .faces()
        .find(|&f| matches!(input.surfaces[input.faces[f].surface], Surface::Cylinder(_)))
        .expect("the run");
    let [lo, hi] = super::working::own_span(&input, run, 0).unwrap();
    assert!(hi - lo > 1.5 * PI, "read plainly: {lo} {hi}");
    let [a, z] = super::working::own_hull(&input, run, 0, TAU).unwrap();
    assert!(
        z - a > 0.45 * PI && z - a < 0.6 * PI,
        "round the circle: {a} {z}"
    );
    // Every fin's span lies in the hull, read a whole period at most away.
    for fin in input.face_loops(run).flat_map(|l| input.loop_fins(l)) {
        let [c, d] = super::working::fin_span(&input, fin, 0).unwrap();
        let shift = ((a - c) / TAU).ceil() * TAU;
        assert!(
            c + shift >= a - 1e-12 && d + shift <= z + 1e-12,
            "{c} {d} in {a} {z}"
        );
    }
}

/// Two cylinders' patches, each between two lines and two arcs, meet
/// nowhere but on the stretches: every place where one patch's lines (in
/// closed form) and arcs (by the sign of the distance to the other
/// cylinder) cross the other patch is within a micrometre of one.
fn all_met(b: &Body, pair: &[FaceId], stretches: &[crate::intersect::Stretch]) {
    use crate::math;
    use std::f64::consts::{PI, TAU};
    struct Patch {
        at: Point3,
        x: Vector3,
        y: Vector3,
        z: Vector3,
        r: f64,
        /// The arc's middle angle and half its span, and the heights.
        mid: f64,
        half: f64,
        h: [f64; 2],
    }
    impl Patch {
        fn point(&self, a: f64, h: f64) -> Point3 {
            let (s, c) = math::sin_cos(a);
            self.at + self.x * (self.r * c) + self.y * (self.r * s) + self.z * h
        }
        fn off(&self, p: Point3) -> f64 {
            let d = p - self.at;
            math::hypot(d.dot(self.x), d.dot(self.y)) - self.r
        }
        fn holds(&self, p: Point3) -> bool {
            let d = p - self.at;
            let a = math::atan2(d.dot(self.y), d.dot(self.x)) - self.mid;
            let a = a - (a / TAU).round() * TAU;
            let h = d.dot(self.z);
            a.abs() <= self.half && self.h[0] <= h && h <= self.h[1]
        }
    }
    let patches: Vec<Patch> = pair
        .iter()
        .map(|&f| {
            let surface = &b.surfaces[b.faces[f].surface];
            let Surface::Cylinder(c) = surface else {
                panic!("a cylinder")
            };
            let frame = surface.frame().unwrap();
            let (x, z) = (frame.x().get(), frame.z().get());
            let mut p = Patch {
                at: frame.origin(),
                x,
                y: z.cross(x),
                z,
                r: c.radius(),
                mid: 0.0,
                half: 0.0,
                h: [f64::INFINITY, f64::NEG_INFINITY],
            };
            for fin in b.face_loops(f).flat_map(|l| b.loop_fins(l)) {
                let e = &b.edges[b.fins[fin].edge];
                let ends = [e.start, e.end].map(|v| b.vertices[v].point);
                for q in ends {
                    let h = (q - p.at).dot(p.z);
                    p.h = [p.h[0].min(h), p.h[1].max(h)];
                }
                if matches!(b.curves[e.curve], Curve::Circle(_)) {
                    let angle = |q: Point3| math::atan2((q - p.at).dot(p.y), (q - p.at).dot(p.x));
                    let turn = |a: f64| a - (a / TAU).round() * TAU;
                    let m = b.curves[e.curve].point(0.5 * (e.interval[0] + e.interval[1]));
                    p.mid = angle(m);
                    p.half = turn(angle(ends[0]) - p.mid).abs();
                    assert!((turn(angle(ends[1]) - p.mid).abs() - p.half).abs() < 1e-9);
                    assert!(p.half < PI);
                }
            }
            p
        })
        .collect();
    // The stretches as points a few micrometres apart, by height along the
    // first patch in steps of 50 µm.
    const STEP: f64 = 5e-5;
    let slot = |p: Point3| ((p - patches[0].at).dot(patches[0].z) / STEP).floor() as i64;
    let mut near: std::collections::BTreeMap<i64, Vec<[Point3; 2]>> = Default::default();
    for s in stretches {
        let at = |k: i32| {
            s.curve
                .point(s.range[0] + (s.range[1] - s.range[0]) * f64::from(k) / 40_000.0)
        };
        let mut a = at(0);
        for k in 1..=40_000 {
            let c = at(k);
            near.entry(slot(a)).or_default().push([a, c]);
            a = c;
        }
    }
    let on = |p: Point3| {
        let i = slot(p);
        near.range(i - 1..=i + 1)
            .flat_map(|(_, v)| v)
            .any(|&[a, c]| {
                let (d, e) = (c - a, p - a);
                let t = (e.dot(d) / d.dot(d)).clamp(0.0, 1.0);
                p.distance(a + d * t) < 1e-6
            })
    };
    let mut found = 0;
    for (p, q) in [(&patches[0], &patches[1]), (&patches[1], &patches[0])] {
        // Lines: evenly over the patch, its edges among them.
        for k in 0..=20_000 {
            let a = p.mid + p.half * (f64::from(k) / 10_000.0 - 1.0);
            let o = p.point(a, 0.0);
            let flat = |v: Vector3| v - q.z * v.dot(q.z);
            let (w, d) = (flat(o - q.at), flat(p.z));
            let (aa, bb, cc) = (d.dot(d), w.dot(d), w.dot(w) - q.r * q.r);
            let disc = bb * bb - aa * cc;
            if disc < 0.0 {
                continue;
            }
            for sign in [-1.0, 1.0] {
                let h = (-bb + sign * disc.sqrt()) / aa;
                let x = o + p.z * h;
                if h >= p.h[0] && h <= p.h[1] && q.holds(x) {
                    assert!(on(x), "missed at {x:?}");
                    found += 1;
                }
            }
        }
        // Arcs: evenly along the patch, its ends among them.
        for k in 0..=4000 {
            let h = p.h[0] + (p.h[1] - p.h[0]) * f64::from(k) / 4000.0;
            let angle = |i: i32| p.mid + p.half * (f64::from(i) / 1000.0 - 1.0);
            let mut last = q.off(p.point(angle(0), h));
            for i in 1..=2000 {
                let now = q.off(p.point(angle(i), h));
                if (last < 0.0) != (now < 0.0) {
                    let (mut lo, mut hi) = (angle(i - 1), angle(i));
                    for _ in 0..50 {
                        let m = 0.5 * (lo + hi);
                        if (q.off(p.point(m, h)) < 0.0) == (last < 0.0) {
                            lo = m;
                        } else {
                            hi = m;
                        }
                    }
                    let x = p.point(lo, h);
                    if q.holds(x) {
                        assert!(on(x), "missed at {x:?}");
                        found += 1;
                    }
                }
                last = now;
            }
        }
    }
    assert!(found > 10_000, "{found} crossings");
}

/// A committed cut's pair (plan 20.B): carried over the rung's box (the
/// work cut) the pair is `Uncertain` in a first build within a rung's
/// cap; carried over their near boxes, with every input face but the pair
/// counted deleted, their working faces' boxes are apart, so the table
/// never meets them. One pair (`meets`) does meet over the rung's box, in
/// a loop of two stretches: its fit ran backwards at the loop's tip and
/// failed until #2583.
fn apart_over_near_boxes(input: &[u8], work: &[u8], meets: bool) {
    use crate::codec::decode_body;
    let input = decode_body(input).unwrap();
    let work = decode_body(work).unwrap();
    let pair: Vec<FaceId> = work.faces().collect();
    assert_eq!(pair.len(), 2);
    let inputs: Vec<FaceId> = pair
        .iter()
        .map(|&w| match input.by_name(work.faces[w].name) {
            Some(EntityId::Face(f)) => f,
            _ => panic!("no input face for {w:?}"),
        })
        .collect();
    // Over the rung's box: uncertain in a first build (no tube contact
    // there), within a rung's cap, or met there on both surfaces, never
    // turning back.
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let met = m.first_build(|| {
        m.capped(crate::work::Scope::Rung, || {
            crate::intersect::face_face_in((&work, pair[0]), (&work, pair[1]), &m)
        })
    });
    if meets {
        let Ok(crate::intersect::FaceMeet::Meet {
            stretches,
            contacts,
            ..
        }) = met
        else {
            panic!("not met over the rung's box: {met:?}");
        };
        assert_eq!((stretches.len(), contacts.len()), (2, 0));
        for s in &stretches {
            let mut last: Option<Vector3> = None;
            for k in 0..=2000 {
                let t = s.range[0] + (s.range[1] - s.range[0]) * f64::from(k) / 2000.0;
                let c = s.curve.eval(t);
                for &f in &pair {
                    let off = work.surfaces[work.faces[f].surface].distance(c.point);
                    assert!(off <= s.tolerance, "{off} off at {t}");
                }
                assert!(last.is_none_or(|l| l.dot(c.d1) > 0.0), "back at {t}");
                last = Some(c.d1);
            }
        }
        all_met(&work, &pair, &stretches);
    } else {
        assert!(met.is_err(), "met over the rung's box: {met:?}");
    }
    // Every other input face is changed.
    let changes = Changes {
        deleted: input.faces().filter(|f| !inputs.contains(f)).collect(),
        ..Changes::default()
    };
    let region = super::region::Region {
        changed: changes.deleted.clone(),
        faces: input.faces().collect(),
        frontier: Default::default(),
    };
    let x = (0..2)
        .map(|k| crate::intersect::face_box(&work, pair[k]))
        .reduce(|a, b| a.union(&b))
        .unwrap();
    let apart = |over: &dyn Fn(FaceId) -> Box3| {
        let b = [0, 1].map(|k| {
            let f = inputs[k];
            let w = super::working::working(&input, f, None, input.faces[f].sense, true, &over(f))
                .unwrap();
            let (sheet, _) = crate::sheet::from_surface(K, &w.surface, w.rect).unwrap();
            let sf = sheet.faces().next().unwrap();
            crate::intersect::face_box(&sheet, sf)
        });
        !b[0].intersects(&b[1])
    };
    assert!(apart(&|f| super::near::near_box(
        &input, &changes, &region, f, &x, 0
    )));
    // It is the near boxes that part them: over the rung's box they aren't.
    assert!(!apart(&|_| x));
}

/// FTC 07 rd's rung-2 pair after 20.A (#652, census IV): cylinder
/// `18dae4b7` and NURBS `33b57350`, both working, no shared edge, the
/// cylinder carried 0.34 m from an input 0.4 mm tall.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_07s_carried_pair_is_apart_over_near_boxes() {
    apart_over_near_boxes(
        include_bytes!("../../../tests/data/nist_ftc_07_near_input.body"),
        include_bytes!("../../../tests/data/nist_ftc_07_near_work.body"),
        false,
    );
}

/// FTC 10's rung-2 pair (#652, census V): torus `a289199e` and the
/// cylinder `24401201` continuing its tube, touching no deleted face,
/// the cylinder carried 0.5 m along its axis.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_10s_tube_pair_is_apart_over_near_boxes() {
    apart_over_near_boxes(
        include_bytes!("../../../tests/data/nist_ftc_10_near_input.body"),
        include_bytes!("../../../tests/data/nist_ftc_10_near_work.body"),
        false,
    );
}

/// STC 10 #3044's rung-2 pair (#658, census V): torus `e550357e` and
/// cylinder `872b2691`, FTC 10's shape in another edition.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn stc_10s_tube_pair_is_apart_over_near_boxes() {
    apart_over_near_boxes(
        include_bytes!("../../../tests/data/nist_stc_10_near_input.body"),
        include_bytes!("../../../tests/data/nist_stc_10_near_work.body"),
        false,
    );
}

/// CTC 02 with PMI's rung-3 pair (#658, censuses IV and V): cylinders
/// `a9b6e499` (6 mm) and `8031cb1f` (1.42 mm), axes 2° apart, each
/// carried about 0.9 m along y.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ctc_02s_carried_cylinders_are_apart_over_near_boxes() {
    apart_over_near_boxes(
        include_bytes!("../../../tests/data/nist_ctc_02_near_input.body"),
        include_bytes!("../../../tests/data/nist_ctc_02_near_work.body"),
        true,
    );
}

/// A committed cut's untouched pair (plan 21.A, census VI): carried over
/// the rung's box (the work cut) and met, as main's narrowed build meets
/// them, the pair is `Uncertain` within a rung's cap. Neither face of the
/// input cut touches a change, and both are left as they are: a narrowed
/// build pins both, copies them with their input edges, and never meets
/// them. Where the pair shares an input edge (`shared`), it is kept.
fn untouched_pair(input: &[u8], work: &[u8], shared: bool) {
    use crate::codec::decode_body;
    use std::collections::BTreeSet;
    let input = decode_body(input).unwrap();
    let work = decode_body(work).unwrap();
    let pair: Vec<FaceId> = work.faces().collect();
    assert_eq!(pair.len(), 2);
    let inputs: Vec<FaceId> = pair
        .iter()
        .map(|&w| match input.by_name(work.faces[w].name) {
            Some(EntityId::Face(f)) => f,
            _ => panic!("no input face for {w:?}"),
        })
        .collect();
    // unmetered: a unit test, capped as a rung is.
    let m = crate::work::Meter::free();
    let met = m.capped(crate::work::Scope::Rung, || {
        crate::intersect::face_face_in((&work, pair[0]), (&work, pair[1]), &m)
    });
    assert!(met.is_err(), "met over the rung's box: {met:?}");
    // The input cut is the pair and every face sharing a vertex with
    // either; census VI found no changed face among them, so none is
    // changed here. Both faces of the pair are pinned.
    let region = super::region::Region {
        changed: BTreeSet::new(),
        faces: input.faces().collect(),
        frontier: Default::default(),
    };
    let still = |f: FaceId| region.faces.contains(&f);
    let pins = super::near::pinned(&input, &region, &still, &BTreeSet::new());
    for &f in &inputs {
        assert!(pins.contains(&f), "{f:?} not pinned: {pins:?}");
    }
    // Built pinned: copied with their own edges, the shared ones too, and
    // never a pair of the table.
    let rest = region.without(&input, &pins);
    let ws = BTreeMap::new();
    // unmetered: a unit test.
    let w = super::body::work_body(K, &input, &rest, &ws, &crate::work::Meter::free())
        .unwrap()
        .pinning(&pins);
    let back: BTreeMap<FaceId, FaceId> = w.origin.iter().map(|(&wf, &i)| (i, wf)).collect();
    let (a, b) = (back[&inputs[0]], back[&inputs[1]]);
    assert!(w.pinned.contains(&a) && w.pinned.contains(&b));
    assert!(!w.pairs().contains(&(a.min(b), a.max(b))));
    let kept = w
        .body
        .edges()
        .filter(|&e| {
            let fs: Vec<FaceId> = w
                .body
                .edge_fins(e)
                .map(|fin| w.body.loops[w.body.fins[fin].loop_].face)
                .collect();
            fs.contains(&a) && fs.contains(&b)
        })
        .count();
    assert_eq!(kept > 0, shared, "the pair's shared input edges: {kept}");
}

/// FTC 07 rd's rung-3 pair after 20.B (#652, census V and VI): torus
/// `14131c92` and plane `9d1d527c`, both touching no change, overlapping,
/// sharing no input edge (census VI), so no shared edge is asserted.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_07s_untouched_pair_is_pinned() {
    untouched_pair(
        include_bytes!("../../../tests/data/nist_ftc_07_pinned_input.body"),
        include_bytes!("../../../tests/data/nist_ftc_07_pinned_work.body"),
        false,
    );
}

/// CTC 02 with PMI's retry pair after 20.B (#658, #295): plane
/// `74fca8b1`, working, and NURBS `b150cb1a`, outside rung 3's region,
/// both touching no change, tangent along their shared frontier edge
/// (census VI).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ctc_02s_untouched_pair_is_pinned() {
    untouched_pair(
        include_bytes!("../../../tests/data/nist_ctc_02_pinned_input.body"),
        include_bytes!("../../../tests/data/nist_ctc_02_pinned_work.body"),
        true,
    );
}

/// CTC 02 with PMI's far loop (censuses X to XII, plan 24.D): plane
/// `06252748`, working, and NURBS `f0fefb8d`, pinned, tangent along the
/// closed input edge `2d33569a` (tolerance 6.9e-5), 0.24 m from the
/// blends. Met along that edge as a held seam it needs 2.83e-4, past the
/// cap: the NURBS face's pcurve certified within ten edge tolerances.
/// Certified to the cap, it is within 7.51e-5.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ctc_02s_far_loop_is_past_the_cap_held_and_within_it_capped() {
    use crate::codec::decode_body;
    use crate::intersect::{FaceMeet, SeamKind, known_seam};
    let input = decode_body(include_bytes!(
        "../../../tests/data/nist_ctc_02_far_loop_input.body"
    ))
    .unwrap();
    let work = decode_body(include_bytes!(
        "../../../tests/data/nist_ctc_02_far_loop_work.body"
    ))
    .unwrap();
    let by_name = |b: &Body, n: Name| match b.by_name(n) {
        Some(EntityId::Face(f)) => f,
        _ => panic!("no face {n:?}"),
    };
    let e = input
        .edges()
        .find(|&e| input.edges[e].name.to_u128() >> 96 == 0x2d33569a)
        .expect("the far loop");
    let fs: Vec<FaceId> = input
        .edge_fins(e)
        .map(|fin| input.loops[input.fins[fin].loop_].face)
        .collect();
    let (wa, wb) = (
        by_name(&work, input.faces[fs[0]].name),
        by_name(&work, input.faces[fs[1]].name),
    );
    let m = crate::work::Meter::free(); // unmetered: a unit test
    let tolerances = |r: FaceMeet| match r {
        FaceMeet::Meet { stretches, .. } => {
            stretches.iter().map(|s| s.tolerance).collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    let mut seam = super::body::seam_for(&input, e, (&work, wa), (&work, wb), SeamKind::Fixed)
        .expect("the held seam");
    let cap = crate::tol::TOLERANCE_CAP;
    let held = tolerances(known_seam((&work, wa), (&work, wb), &[seam.clone()], &m).unwrap());
    assert!(
        held.iter().any(|&t| t > cap),
        "held within the cap: {held:?}"
    );
    seam.capped = true;
    let capped = tolerances(known_seam((&work, wa), (&work, wb), &[seam], &m).unwrap());
    assert!(!capped.is_empty());
    assert!(capped.iter().all(|&t| t <= cap), "{capped:?}");
}

/// Plan 21.A: the block's top raised 0.2, over the whole body (rung 2's
/// region). The bottom touches no change: a narrowed build pins it and
/// builds the taller box, as the first build does.
#[test]
fn a_raised_blocks_bottom_is_pinned_and_it_builds_the_taller_box() {
    use super::{Build, Rung, attempt};
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    assert!(whole.whole(&b));
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let built = |r: Rung| match r {
        Rung::Done(r) => r.ok().map(|(o, _)| o),
        _ => None,
    };
    let first = built(attempt(K, &b, &changes, &whole, &bx, 2, Build::First, &m))
        .expect("the first build builds");
    let pinned = built(attempt(K, &b, &changes, &whole, &bx, 2, Build::Only, &m))
        .expect("the pinned build builds");
    assert_eq!(crate::check::check(&pinned), []);
    assert!((volume(&pinned) - volume(&first)).abs() < 1e-9);
    assert!((volume(&pinned) - 1.0 * 0.6 * 0.6).abs() < 1e-9);
    // The bottom, pinned, is its input face: its name and its surface.
    let bottom = face_of(&b, FaceRole::MinusZ);
    let Some(EntityId::Face(o)) = pinned.by_name(b.faces[bottom].name) else {
        panic!("no bottom");
    };
    assert_eq!(
        pinned.surfaces[pinned.faces[o].surface],
        b.surfaces[b.faces[bottom].surface]
    );
}

/// Plan 21.A: a wrong pin gives a refusal, never a wrong body. The same
/// raised block with its +x side pinned, which has to grow to the new
/// top: the walk fails and the rung climbs.
#[test]
fn a_pin_that_must_grow_fails_its_walk() {
    use super::{Build, Rung, attempt_with};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let side = BTreeSet::from([face_of(&b, FaceRole::PlusX)]);
    let r = attempt_with(
        K,
        &b,
        &changes,
        &whole,
        &bx,
        2,
        Build::Only,
        Some(&side),
        &m,
    );
    let what = match &r {
        Rung::Done(d) => format!("done: {:?}", d.as_ref().as_ref().map(|_| ())),
        Rung::Next(e) => format!("next: {e:?}"),
        Rung::Walked(e) => format!("walked: {e:?}"),
        Rung::Uncertain(e) => format!("uncertain: {e:?}"),
        Rung::Unchanged => "unchanged".into(),
    };
    assert!(matches!(r, Rung::Walked(_) | Rung::Next(_)), "{what}");
}

/// Design 919, plan 23.A: a wrong pin released. The raised block with its
/// +y side pinned (21.A's wrong pin, on the side census VIII found the
/// failing piece's arcs lie on): the narrowed build's walk fails
/// `Clipped` at a working face and asks room first (Decision 3), never a
/// release; built with the pin released, alone or with the room asked,
/// the build builds the taller box, the side keeping its name. Here room
/// never runs out (a flat face's near box doubles on its thin axis), so
/// the narrowed rung answers as its first build did: the release through
/// `narrowed_rung` is the twin's (`tests/retrim.rs`) and the
/// `released_pin` golden's. In debug, as CI runs it.
#[test]
fn a_wrong_pin_released_builds_the_taller_box() {
    use super::near::{Adjust, Adjusts};
    use super::{Build, Rung, attempt_adjusted, narrowed_rung};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let side = face_of(&b, FaceRole::PlusY);
    let forced = BTreeSet::from([side]);
    let build = |adjusts: &Adjusts| {
        let mut ask = None;
        let r = attempt_adjusted(
            K,
            &b,
            &changes,
            &whole,
            &bx,
            2,
            Build::Only,
            Some(&forced),
            adjusts,
            &mut ask,
            &m,
        );
        (r, ask)
    };
    // The narrowed build alone: its walk fails, and room is asked first.
    let (r, ask) = build(&Adjusts::new());
    assert!(matches!(r, Rung::Walked(_)), "{}", what(&r));
    let room = ask.expect("room asked");
    assert!(!room.is_empty());
    assert!(
        room.values().all(|a| matches!(a, Adjust::Room(1))),
        "{room:?}"
    );
    // Released alone, and released with the room asked kept: the build
    // builds the taller box, and the side keeps its name.
    let mut roomy = room.clone();
    roomy.insert(side, Adjust::Released);
    for adjusts in [Adjusts::from([(side, Adjust::Released)]), roomy] {
        let (r, again) = build(&adjusts);
        let Rung::Done(d) = r else {
            panic!("{adjusts:?}: {}", what(&r));
        };
        let (o, _) = (*d).unwrap_or_else(|e| panic!("{adjusts:?}: {e:?}"));
        assert!(again.is_none());
        assert_eq!(crate::check::check(&o), []);
        assert_eq!(crate::check::check_intersections(&o), []);
        assert!(
            (volume(&o) - 1.0 * 0.6 * 0.6).abs() < 1e-9,
            "{}",
            volume(&o)
        );
        assert!(
            o.by_name(b.faces[side].name).is_some(),
            "the side keeps its name"
        );
    }
    // Room never runs out here: the narrowed rung's first answer stands.
    let r = narrowed_rung(
        K,
        &b,
        &changes,
        &whole,
        &bx,
        2,
        Build::Only,
        Some(&forced),
        &|| false,
        &m,
    );
    assert!(matches!(r, Rung::Walked(_)), "{}", what(&r));
}

/// Plan 21.C: a walk that fails with no seed set in conflict reports its
/// failure as before; the retry never runs. The raised block with its
/// +x side wrongly pinned (21.A's test) fails its walk with no shortcut
/// seed (nothing is deleted).
#[test]
fn a_failed_walk_with_nothing_to_yield_fails_as_before() {
    use super::{Build, Rung, attempt_with};
    use std::collections::BTreeSet;
    let b = block();
    let changes = raised(&b, 0.2);
    let changed = changes.motion.keys().copied().collect();
    let whole = super::region::region(&b, &changed).grown(&b);
    let bx = super::body::region_box(&b, &whole, super::reach(&b, &changes));
    let side = BTreeSet::from([face_of(&b, FaceRole::PlusX)]);
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let r = attempt_with(
        K,
        &b,
        &changes,
        &whole,
        &bx,
        2,
        Build::Only,
        Some(&side),
        &m,
    );
    assert!(matches!(r, Rung::Walked(_) | Rung::Next(_)));
    assert!(changes.deleted.is_empty());
}

/// Where the twin's slot starts (through the block's -x side), how far
/// before the round it ends, and the rung and build whose walk clips
/// (plan 22.A: census VII found the plan's slot, starting inside the
/// block, never clips; this one does).
const TWIN_START: f64 = -0.01;
const TWIN_SHORT: f64 = 0.05;
const TWIN_RUNG: usize = 3;
const TWIN_BUILD: super::Build = super::Build::Only;

/// Plan 22.A's twin in the crate: `pinned_faces`' block 0.2 × 0.1 × 0.05
/// with its +x top edge rounded 0.01, and a slot 0.02 wide and deep from
/// `start` (through the -x side) to `short` before the round
/// (ryukei-testkit's `near_room` is this body, with the same keys).
/// Returns it and the slot's far end.
fn run_out_slot(start: f64, short: f64) -> (Body, FaceId) {
    use crate::blend::{BlendKind, EdgeBlend, blend};
    let k = OpKey(0x21a0);
    let (b, _) = primitive::block(k, 0.2, 0.1, 0.05, &Rigid::IDENTITY).unwrap();
    let face = |r: FaceRole| match b.by_name(Name::derive(k, Role::Face(r), &[])) {
        Some(EntityId::Face(f)) => f,
        _ => panic!("no face {r:?}"),
    };
    let (px, pz) = (face(FaceRole::PlusX), face(FaceRole::PlusZ));
    let edge = b
        .edges()
        .find(|&e| {
            let fs: Vec<FaceId> = b
                .edge_fins(e)
                .map(|fin| b.loops[b.fins[fin].loop_].face)
                .collect();
            fs.contains(&px) && fs.contains(&pz)
        })
        .expect("the +x top edge");
    let (r, _) = blend(
        OpKey(0x21a1),
        &b,
        &[EdgeBlend {
            edge: b.edges[edge].name,
            kind: BlendKind::Fillet { radius: 0.01 },
        }],
    )
    .unwrap();
    let end = 0.2 - 0.01 - short;
    let (slot, _) =
        primitive::block(OpKey(0x22a2), end - start, 0.02, 0.03, &Rigid::IDENTITY).unwrap();
    let (s, _) = boolean(
        OpKey(0x22a3),
        BooleanOp::Subtract,
        &r,
        &[Tool {
            key: ToolKey(1),
            body: &slot,
            place: Rigid::translation(Vector3::new(start, 0.04, 0.03)),
        }],
    )
    .unwrap();
    let far = s
        .faces()
        .find(|&f| {
            let bx = crate::intersect::face_box(&s, f);
            matches!(
                s.surfaces[s.faces[f].surface],
                crate::geom::Surface::Plane(_)
            ) && (bx.min().x - end).abs() < 1e-9
                && (bx.max().x - end).abs() < 1e-9
        })
        .expect("the slot's far end");
    (s, far)
}

/// The twin's run-out volume: the rounded block less the slot's section
/// from the -x side to the +x side, the round's part included.
fn run_out_volume() -> f64 {
    let quarter = core::f64::consts::FRAC_PI_4 * 1e-4;
    let block = 0.2 * 0.1 * 0.05 - (1e-4 - quarter) * 0.1;
    let under = (0.2 - 0.01) * 0.02 + 0.01 * (0.02 - 0.01) + quarter;
    block - 0.02 * under
}

/// Design 724: the twin's narrowed build clips the top, which touches the
/// change, and asks room; its first build asks nothing. Given room, the
/// top and the walls run on but the floor, given none, is dropped: that
/// build doesn't answer and asks room for the floor (plan 22.A's guard;
/// unguarded it answered a body of two shells, the slot cut through to
/// the bottom, volume 0.000798 for 0.000918, checking clean). Given it,
/// the rung builds the run-out slot, which checks clean.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_clipped_face_given_room_runs_the_slot_out() {
    use super::near::Adjusts;
    use super::{Rung, adjusting, attempt_adjusted};
    use std::collections::BTreeSet;
    let (b, end) = run_out_slot(TWIN_START, TWIN_SHORT);
    let changes = Changes {
        deleted: BTreeSet::from([end]),
        ..Changes::default()
    };
    let mut region = super::region::region(&b, &changes.deleted);
    for _ in 2..=TWIN_RUNG {
        region = region.grown(&b);
    }
    let mut bx = super::body::region_box(&b, &region, super::reach(&b, &changes));
    if TWIN_RUNG == 1 {
        bx = super::body::doubled(&bx);
    }
    // unmetered: a unit test.
    let m = crate::work::Meter::free();
    let build = |which: super::Build, adjusts: &Adjusts| {
        let mut ask = None;
        let r = attempt_adjusted(
            K, &b, &changes, &region, &bx, TWIN_RUNG, which, None, adjusts, &mut ask, &m,
        );
        (r, ask)
    };
    let (_, ask) = build(super::Build::First, &Adjusts::new());
    assert_eq!(ask, None, "a first build asks nothing");
    let (first, ask) = build(TWIN_BUILD, &Adjusts::new());
    assert!(
        matches!(first, Rung::Walked(_)),
        "main's narrowed build clips"
    );
    let asked = ask.expect("room asked");
    assert!(
        asked
            .keys()
            .any(|&f| super::near::touched(&b, &region, f).contains(&end)),
        "room for a face touching the change: {asked:?}"
    );
    // The floor: the plane at z = 0.03 under the slot.
    let floor = b
        .faces()
        .find(|&f| {
            let fb = crate::intersect::face_box(&b, f);
            (fb.min().z - 0.03).abs() < 1e-9 && (fb.max().z - 0.03).abs() < 1e-9
        })
        .expect("the slot's floor");
    assert!(!asked.contains_key(&floor));
    // Given that room, the floor is dropped: no answer, room for it.
    let (r, again) = build(TWIN_BUILD, &asked);
    let Rung::Walked(crate::Error::InvalidTweak(crate::TweakError::RegionTooSmall { face })) = r
    else {
        panic!("a build dropping the floor answered");
    };
    assert_eq!(face, b.faces[floor].name);
    let again = again.expect("room asked for the floor");
    assert!(again.contains_key(&floor), "{again:?}");
    let r = adjusting((first, Some(asked)), &|| false, |a: &Adjusts| {
        build(TWIN_BUILD, a)
    });
    let Rung::Done(d) = r else {
        panic!("no adjusted build built");
    };
    let (o, _) = (*d).unwrap();
    let (v, want) = (volume(&o), run_out_volume());
    assert!((v - want).abs() <= 2e-3 * want, "{v} {want}");
    assert_eq!(o.counts().faces, 12);
    assert_eq!(o.counts().shells, b.counts().shells);
}

/// Plan 22.A's guard, through the whole delete (the regression the
/// coxswain asked for): the twin's end deleted builds one body of the
/// input's shells and the run-out volume, never the two shells of the
/// slot cut through to the bottom (0.000798) that room alone gave.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn room_never_drops_the_slots_floor() {
    for short in [0.04, TWIN_SHORT, 0.06] {
        let (b, end) = run_out_slot(TWIN_START, short);
        let spec = crate::tweak::DeleteSpec {
            faces: vec![b.faces[end].name],
            heal: crate::tweak::Heal::Grow,
        };
        let (o, _) = crate::tweak::delete_faces(OpKey(0x22a5), &b, &spec)
            .unwrap_or_else(|e| panic!("{short}: refused: {e:?}"));
        assert_eq!(crate::check::check_intersections(&o), [], "{short}");
        assert_eq!(o.counts().shells, b.counts().shells, "{short}");
        let (v, want) = (volume(&o), run_out_volume());
        assert!((v - want).abs() <= 2e-3 * want, "{short}: {v} {want}");
    }
}

struct ClipCut {
    body: Body,
    rung: usize,
    x: crate::geom::Box3,
    near: crate::geom::Box3,
    clipped: FaceId,
    changed: std::collections::BTreeSet<FaceId>,
    working: std::collections::BTreeSet<FaceId>,
    points: Vec<crate::geom::Point3>,
}

fn clip_cut(bytes: &[u8], text: &str) -> ClipCut {
    use crate::geom::{Box3, Point3};
    use std::collections::BTreeSet;
    let body = crate::codec::decode_body(bytes).unwrap();
    let face =
        |hex: &str| match body.by_name(Name::from_u128(u128::from_str_radix(hex, 16).unwrap())) {
            Some(EntityId::Face(f)) => f,
            _ => panic!("no face {hex}"),
        };
    let float = |hex: &str| f64::from_bits(u64::from_str_radix(hex, 16).unwrap());
    let boxed =
        |v: Vec<f64>| Box3::new(Point3::new(v[0], v[1], v[2]), Point3::new(v[3], v[4], v[5]));
    let (mut rung, mut x, mut near, mut clipped) = (None, None, None, None);
    let (mut changed, mut working, mut points) = (BTreeSet::new(), BTreeSet::new(), Vec::new());
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("rung") => rung = Some(w.next().unwrap().parse().unwrap()),
            Some("box") => x = Some(boxed(w.map(float).collect())),
            Some("near") => near = Some(boxed(w.map(float).collect())),
            Some("clipped") => clipped = Some(face(w.next().unwrap())),
            Some("changed") => changed.extend(w.map(face)),
            Some("working") => working.extend(w.map(face)),
            Some("point") => {
                let v: Vec<f64> = w.map(float).collect();
                points.push(Point3::new(v[0], v[1], v[2]));
            }
            _ => {}
        }
    }
    let clipped = clipped.expect("a clipped face");
    ClipCut {
        body,
        rung: rung.expect("a rung"),
        x: x.expect("the rung's box"),
        near: near.expect("its near box"),
        clipped,
        changed,
        working,
        points,
    }
}

/// Whether `p` lies strictly inside `b`.
fn strictly_inside(b: &crate::geom::Box3, p: crate::geom::Point3) -> bool {
    let (l, h) = (b.min(), b.max());
    l.x < p.x && p.x < h.x && l.y < p.y && p.y < h.y && l.z < p.z && p.z < h.z
}

/// A cut's clipped face under main's rule: it touches the change, the cut
/// gives the near box the census read, and the walk reached its clipped
/// side at points the near box doesn't hold strictly inside. Returns the
/// cut, its region and changes, for Task 7's room.
fn clipped_at_its_near_box(bytes: &[u8], text: &str) -> (ClipCut, super::region::Region, Changes) {
    let c = clip_cut(bytes, text);
    let region = super::region::Region {
        changed: c.changed.clone(),
        faces: c.body.faces().collect(),
        frontier: Default::default(),
    };
    let changes = Changes {
        deleted: c.changed.clone(),
        ..Changes::default()
    };
    assert!(!super::near::touched(&c.body, &region, c.clipped).is_empty());
    let n = super::near::near_box(&c.body, &changes, &region, c.clipped, &c.x, c.rung);
    assert_eq!(n, c.near, "the cut misses a face the near box needs");
    assert!(!c.points.is_empty());
    for &p in &c.points {
        assert!(!strictly_inside(&n, p), "{p:?} inside {n:?}");
    }
    (c, region, changes)
}

/// A cut's clipped face given room (design 724, plan 22.A): room asked
/// for it holds every clip point strictly inside its adjusted near box,
/// and goes to its working neighbours too.
fn given_room_holds_its_clip(bytes: &[u8], text: &str) {
    let (c, region, changes) = clipped_at_its_near_box(bytes, text);
    let near = |g: FaceId| super::near::near_box(&c.body, &changes, &region, g, &c.x, c.rung);
    let adjusts = super::near::room(
        &c.body,
        &c.working,
        &std::collections::BTreeSet::from([c.clipped]),
        &c.x,
        &super::near::Adjusts::new(),
        &near,
    )
    .expect("room to give");
    let roomy = super::near::adjusted(&c.near, &c.x, adjusts.get(&c.clipped).copied());
    for &p in &c.points {
        assert!(strictly_inside(&roomy, p), "{p:?} outside {roomy:?}");
    }
    assert!(
        adjusts.len() > 1,
        "no working neighbour given room: {adjusts:?}"
    );
}

/// CTC 02 with PMI #295 (#658, census VII): working plane `1294043e`
/// clipped at its near box in rung 3's narrowed retry; given room, its
/// near box holds the clip.
#[test]
fn ctc_02s_plane_is_given_room() {
    given_room_holds_its_clip(
        include_bytes!("../../../tests/data/nist_ctc_02_room.body"),
        include_str!("../../../tests/data/nist_ctc_02_room.txt"),
    );
}

/// STC 10 #3044 (#658, census VII): working plane `ccab7076` (z = 75 mm),
/// whose clipped side a piece of coplanar plane `a7b86e65` reached in rung
/// 2's narrowed retry, clipped at its near box; given room, its near box
/// holds the clip.
#[test]
fn stc_10s_coplanar_plane_is_given_room() {
    given_room_holds_its_clip(
        include_bytes!("../../../tests/data/nist_stc_10_room.body"),
        include_str!("../../../tests/data/nist_stc_10_room.txt"),
    );
}

/// A census VII cut (plan 22.B): a working face, the pin a narrowed build
/// met it at `Uncertain`, and the faces round them (`body`); and the
/// census's reading (`text`): `rung`, `box` (the rung's), `working`,
/// `pin`, `changed` (the changed faces the working face touches) and
/// `near` (its near box before any adjustment), floats as bits.
struct PinCut {
    body: Body,
    rung: usize,
    x: crate::geom::Box3,
    working: FaceId,
    pin: FaceId,
    changed: std::collections::BTreeSet<FaceId>,
    near: crate::geom::Box3,
}

fn pin_cut(bytes: &[u8], text: &str) -> PinCut {
    use crate::geom::{Box3, Point3};
    use std::collections::BTreeSet;
    let body = crate::codec::decode_body(bytes).unwrap();
    let face =
        |hex: &str| match body.by_name(Name::from_u128(u128::from_str_radix(hex, 16).unwrap())) {
            Some(EntityId::Face(f)) => f,
            _ => panic!("no face {hex}"),
        };
    let float = |hex: &str| f64::from_bits(u64::from_str_radix(hex, 16).unwrap());
    let boxed =
        |v: Vec<f64>| Box3::new(Point3::new(v[0], v[1], v[2]), Point3::new(v[3], v[4], v[5]));
    let (mut rung, mut x, mut working, mut pin, mut near) = (None, None, None, None, None);
    let mut changed = BTreeSet::new();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("rung") => rung = Some(w.next().unwrap().parse().unwrap()),
            Some("box") => x = Some(boxed(w.map(float).collect())),
            Some("working") => working = Some(face(w.next().unwrap())),
            Some("pin") => pin = Some(face(w.next().unwrap())),
            Some("changed") => changed.extend(w.map(face)),
            Some("near") => near = Some(boxed(w.map(float).collect())),
            _ => {}
        }
    }
    PinCut {
        body,
        rung: rung.expect("a rung"),
        x: x.expect("the rung's box"),
        working: working.expect("a working face"),
        pin: pin.expect("a pin"),
        changed,
        near: near.expect("its near box"),
    }
}

/// The box of face `f`'s sheet carried over near box `n`, as
/// `attempt_adjusted` carries a face left as it is, and the tolerance
/// `WorkBody::pairs` grows it by.
fn sheet_over(body: &Body, f: FaceId, n: &crate::geom::Box3) -> (crate::geom::Box3, f64) {
    let w = super::working::working(body, f, None, body.faces[f].sense, true, n).unwrap();
    let (sheet, _) = crate::sheet::from_surface(K, &w.surface, w.rect).unwrap();
    let sf = sheet.faces().next().unwrap();
    (
        crate::intersect::face_box(&sheet, sf),
        crate::intersect::max_tolerance((&sheet, sf)),
    )
}

/// A pin cut under main's rule: the cut gives the near box the census
/// read, the pair shares a vertex but no edge (FTC 07 rd's, census VII),
/// and the working face carried over
/// its near box reaches the pin's box, so the table meets them. Returns
/// the cut, its region and changes, for Task 8's cut.
fn reaches_its_pin(bytes: &[u8], text: &str) -> (PinCut, super::region::Region, Changes) {
    let c = pin_cut(bytes, text);
    let region = super::region::Region {
        changed: c.changed.clone(),
        faces: c.body.faces().collect(),
        frontier: Default::default(),
    };
    let changes = Changes {
        deleted: c.changed.clone(),
        ..Changes::default()
    };
    let n = super::near::near_box(&c.body, &changes, &region, c.working, &c.x, c.rung);
    assert_eq!(n, c.near, "the cut misses a face the near box needs");
    // Census VII's reading: the pair shares a vertex, never an edge, so
    // no narrowed build asks it kept off (plan 22.B's Decision 5).
    assert!(
        !super::region::face_vertices(&c.body, c.working)
            .is_disjoint(&super::region::face_vertices(&c.body, c.pin)),
        "the pair shares no vertex"
    );
    assert!(
        !super::shares_edge(&c.body, c.working, c.pin),
        "the pair shares an edge"
    );
    let pin = crate::intersect::face_box(&c.body, c.pin);
    let tp = crate::intersect::max_tolerance((&c.body, c.pin));
    let (sheet, tw) = sheet_over(&c.body, c.working, &n);
    assert!(
        sheet.grow(tw).intersects(&pin.grow(tp)),
        "{sheet:?} apart from {pin:?}"
    );
    (c, region, changes)
}

/// FTC 07 rd (#652, census VII): working NURBS `33b57350`, touching
/// change `374dbdc2`, carried over its near box into pin `f19ffa9e`
/// (0.15 mm tall), which it shares a vertex with and no edge.
#[test]
fn ftc_07s_nurbs_reaches_its_pin() {
    reaches_its_pin(
        include_bytes!("../../../tests/data/nist_ftc_07_pin.body"),
        include_str!("../../../tests/data/nist_ftc_07_pin.txt"),
    );
}

/// FTC 07 rd (#652, census VII): working NURBS `33b57350` can't be kept
/// off pin `f19ffa9e` (plan 22.B): they share a vertex, so the pin's box
/// touches the NURBS' own box on every axis, and no side of its near box
/// can be cut short of the pin and still hold its own box and its
/// changes' (`cut_short`: no side valid, census VII's INSIDE). The cause
/// is recorded on #652 and moves to ryukei 23.
#[test]
fn ftc_07s_nurbs_cannot_be_kept_off_its_pin() {
    use super::near::{Adjusts, cut_short, kept_off, own_box};
    let (c, region, _) = reaches_its_pin(
        include_bytes!("../../../tests/data/nist_ftc_07_pin.body"),
        include_str!("../../../tests/data/nist_ftc_07_pin.txt"),
    );
    let pin = crate::intersect::face_box(&c.body, c.pin);
    let tp = crate::intersect::max_tolerance((&c.body, c.pin));
    let (sheet, tw) = sheet_over(&c.body, c.working, &c.near);
    let must = own_box(&c.body, &region, c.working);
    assert!(must.intersects(&pin), "{must:?} apart from {pin:?}");
    // Neither the sheet's overshoot nor the gap matters: with neither, no
    // side is valid either.
    assert_eq!(cut_short(&c.near, &sheet, &must, &pin, tw + tp), None);
    assert_eq!(cut_short(&c.near, &c.near, &must, &pin, 0.0), None);
    assert_eq!(
        kept_off(
            c.working,
            &c.near,
            &sheet,
            &must,
            &pin,
            tw + tp,
            &Adjusts::new()
        ),
        None
    );
}

/// Plan 25.B (#1176): an ambiguous walk retries with the held seams the
/// table met past the cap, once, and from a build that capped nothing;
/// no other walk failure does, and no build with nothing to cap.
#[test]
fn an_ambiguous_walk_retries_once_with_its_seams_past_the_cap() {
    use super::ambiguous_retry;
    use super::walk::WalkError;
    use std::collections::BTreeSet;
    let b = block();
    let e: Vec<crate::topo::EdgeId> = b.edges().collect();
    let none = BTreeSet::new();
    let some = BTreeSet::from([e[0]]);
    let ambiguous = WalkError::Ambiguous { piece: 3 };
    assert_eq!(
        ambiguous_retry(ambiguous, &none, some.clone()),
        Some(some.clone())
    );
    // Nothing past the cap there: no retry.
    assert_eq!(ambiguous_retry(ambiguous, &none, BTreeSet::new()), None);
    // A build that capped seams never retries again.
    assert_eq!(
        ambiguous_retry(ambiguous, &some, BTreeSet::from([e[1]])),
        None
    );
    // Other walk failures don't.
    for other in [
        WalkError::Open { piece: 3 },
        WalkError::Clipped { piece: 3 },
        WalkError::Halted { piece: 3 },
    ] {
        assert_eq!(
            ambiguous_retry(other, &none, some.clone()),
            None,
            "{other:?}"
        );
    }
}

/// Plan 25.B: a retry answers only if it built; anything else leaves the
/// first failure.
#[test]
fn only_a_retry_that_builds_answers() {
    use super::built;
    assert!(built(built_rung()).is_some());
    assert!(built(walked_rung()).is_none());
    assert!(built(refused_rung()).is_none());
    assert!(built(super::Rung::Unchanged).is_none());
}

/// Plan 25.B: the pairs whose stretches the table met past the cap, at a
/// piece's own face or a face its arcs lie in; a stretch within the cap,
/// an edge of an operand, or a pair touching neither face is not named.
#[test]
fn the_pairs_met_past_the_cap_at_a_piece_are_named() {
    use super::seams_past_cap_at;
    use crate::boolean::FaceRef;
    use crate::boolean::table::{Ge, Member, Table};
    use crate::geom::{Curve, Curve2, Line, Line2, Point2, Point3, Vector2};
    use crate::topo::Sense;
    use std::collections::{BTreeMap, BTreeSet};
    let b = block();
    let fs: Vec<FaceId> = b.faces().collect();
    let (own, lies, x, y) = (fs[0], fs[1], fs[2], fs[3]);
    let fr = |face| FaceRef { op: 0, face };
    let cap = crate::tol::TOLERANCE_CAP;
    let line = Curve::Line(Line::new(Point3::ORIGIN, Vector3::new(1.0, 0.0, 0.0)).unwrap());
    let line2 = Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
    let ge = |tolerance: f64, member: Member, on: &[FaceId]| Ge {
        start: 0,
        end: 0,
        curve: line.clone(),
        interval: [0.0, 1.0],
        tolerance,
        members: vec![member],
        pcurves: on
            .iter()
            .map(|&f| (fr(f), (line2.clone(), [0.0, 1.0])))
            .collect::<BTreeMap<_, _>>(),
    };
    let stretch = |pair| Member::Stretch { pair, index: 0 };
    let table = Table {
        // Pair 0: own and x; pair 1: lies and y; pair 2: x and y.
        pairs: vec![(fr(own), fr(x)), (fr(y), fr(lies)), (fr(x), fr(y))],
        edges: vec![
            // The piece's arc: it lies in `lies`.
            ge(1e-8, stretch(2), &[lies]),
            // Past the cap on pair 0 (own) and pair 1 (lies): named.
            ge(2.0 * cap, stretch(0), &[]),
            ge(2.0 * cap, stretch(1), &[]),
            // Past the cap on pair 2 (x and y): neither face is at the piece.
            ge(2.0 * cap, stretch(2), &[]),
        ],
        ..Default::default()
    };
    let arcs = [(0usize, Sense::Forward)];
    let named = seams_past_cap_at(&table, own, &arcs);
    let pair = |a: FaceId, b: FaceId| (a.min(b), a.max(b));
    assert_eq!(named, BTreeSet::from([pair(own, x), pair(lies, y)]));
    // Within the cap: nothing.
    let mut within = table.clone();
    for g in &mut within.edges {
        g.tolerance = cap;
    }
    assert!(seams_past_cap_at(&within, own, &arcs).is_empty());
}

/// Plan 25.B: the held seams whose two faces stand, in the working body,
/// for a named pair; a held seam on another pair, or a face with no
/// working face, is not named.
#[test]
fn the_held_seams_of_named_pairs_are_named() {
    use super::held::{Held, seams_of_pairs};
    use crate::intersect::SeamKind;
    use std::collections::{BTreeMap, BTreeSet};
    let b = block();
    let edges: Vec<crate::topo::EdgeId> = b.edges().collect();
    let held_of = |e: crate::topo::EdgeId| {
        let fs: Vec<FaceId> = b
            .edge_fins(e)
            .map(|fin| b.loops[b.fins[fin].loop_].face)
            .collect();
        Held {
            edge: e,
            faces: [fs[0], fs[1]],
            kind: SeamKind::Fixed,
            smooth: false,
        }
    };
    let held = vec![held_of(edges[0]), held_of(edges[1])];
    // The working body as the input, face for face.
    let origin: BTreeMap<FaceId, FaceId> = b.faces().map(|f| (f, f)).collect();
    let [a, c] = held[0].faces;
    let pairs = BTreeSet::from([(a.min(c), a.max(c))]);
    assert_eq!(
        seams_of_pairs(&origin, &held, &pairs),
        BTreeSet::from([edges[0]])
    );
    assert!(seams_of_pairs(&origin, &held, &BTreeSet::new()).is_empty());
    // A face with no working face: not named.
    let mut partial = origin.clone();
    partial.remove(&a);
    assert!(!seams_of_pairs(&partial, &held, &pairs).contains(&edges[0]));
}

/// Plan 25.C: a re-trim under two keys is one body after renaming: it runs
/// under the neutral key, and its made names are derived again under the
/// caller's, sorted stretches sorted again there.
#[test]
fn a_retrim_under_two_keys_is_one_body_after_renaming() {
    use crate::name::record::recording;
    use std::cell::RefCell;
    let b = block();
    let changes = raised(&b, 0.25);
    let m = crate::work::Meter::free(); // unmetered: a unit test
    let run =
        |k: OpKey| super::retrim_with(k, &b, &changes, super::Narrow::AfterUncertain, &m).unwrap();
    let from = OpKey(0x25c0);
    let ((a, ja), d) = recording(|| run(from));
    for to in (1..8).map(|i| OpKey(0x25c0 + i)) {
        let (o, jo) = run(to);
        let memo = RefCell::new(BTreeMap::new());
        let f = |n| d.rekey(from, to, n, &mut memo.borrow_mut());
        assert_eq!(a.renamed(f).unwrap().dump(), o.dump(), "{to:?}");
        let mut x: Vec<String> = ja
            .renamed(f)
            .events()
            .iter()
            .map(|e| format!("{e:?}"))
            .collect();
        let mut y: Vec<String> = jo.events().iter().map(|e| format!("{e:?}")).collect();
        x.sort();
        y.sort();
        assert_eq!(x, y, "{to:?}");
    }
}

/// Plan 26.A: FTC 07's torus/cylinder pair, tangent all along its seam
/// and withheld (the guard above), is not traced whole: the table
/// answers `Uncertain` having spent little more than the first trace's
/// cap. Marked not smooth, or with a second seam that isn't, the same
/// pair is traced on, as before.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn ftc_07s_smooth_seam_withheld_is_not_traced_whole() {
    use crate::boolean::table::{Scope, build_capped};
    use crate::codec::decode_body;
    let input = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_input.body"
    ))
    .unwrap();
    let work = decode_body(include_bytes!(
        "../../../tests/data/nist_ftc_07_seam_work.body"
    ))
    .unwrap();
    let e = input
        .edges()
        .find(|&e| input.edge_fins(e).count() == 2)
        .expect("the seam edge");
    assert_eq!(super::held::held_class(&input, e), Some(true));
    let fins: Vec<_> = input.edge_fins(e).collect();
    let face = |fin| input.loops[input.fins[fin].loop_].face;
    let working = |f: FaceId| match work.by_name(input.faces[f].name) {
        Some(EntityId::Face(w)) => w,
        _ => panic!("no working face for {f:?}"),
    };
    let (wa, wb) = (working(face(fins[0])), working(face(fins[1])));
    let spent = |smooth: &[bool]| {
        let mut seam = super::body::seam_for(
            &input,
            e,
            (&work, wa),
            (&work, wb),
            crate::intersect::SeamKind::Running,
        )
        .expect("with pcurves");
        let key = if wa < wb {
            (wa, wb)
        } else {
            seam.pcurves.swap(0, 1);
            (wb, wa)
        };
        let pairs: std::collections::BTreeSet<(FaceId, FaceId)> = [key].into();
        // The seam once for each flag.
        let list = smooth
            .iter()
            .map(|&smooth| crate::intersect::Seam {
                smooth,
                ..seam.clone()
            })
            .collect();
        let seams: crate::intersect::Seams = [(key, list)].into();
        let w = crate::work::Work::unlimited();
        let m = crate::work::Meter::new(&w);
        let ops = [work.clone()];
        // Under a cap of its own, so the whole trace stops soon.
        let r = m.capped_by(1 << 20, || {
            build_capped(
                &ops,
                Scope::Pairs(&pairs),
                Some(crate::work::Scope::Meet),
                Some(&seams),
                None,
                &m,
            )
        });
        assert!(r.is_err(), "the pair never certifies");
        m.spent()
    };
    let (smooth, traced) = (spent(&[true]), spent(&[false]));
    eprintln!("ftc 07's smooth pair: {smooth} units");
    // The first trace's cap and both faces' rails searches, at five units
    // a part since plan 26.B: 441,693 units (about 141,000, under
    // `1 << 18`, at one).
    assert!(smooth < 1 << 19, "{smooth}");
    assert!(traced > 1 << 20, "{traced}");
    // One seam of two not smooth: every seam must be, so it is traced.
    let mixed = spent(&[true, false]);
    assert!(mixed > 1 << 20, "{mixed}");
}

/// The bent rod with its far cap (the plane at y = 3) and the seam where
/// that end's cylinder leaves the bend, a circle of radius 0.3 the two
/// are tangent along, given `tolerance`: the cap, the cylinder, the bend
/// and the seam (#1186, plan 27.A). Moving the cap re-trims the cylinder
/// alone, so the seam is held at the frontier, and its pair's first trace
/// fails, so the table meets the pair along the seam.
fn loose_rod(tolerance: f64) -> (Body, FaceId, [FaceId; 2], crate::topo::EdgeId) {
    use crate::geom::Surface;
    use crate::intersect::face_box;
    use crate::tol::Tolerance;
    let (mut b, _) = crate::testing::bent_rod();
    let faces_of = |b: &Body, e: crate::topo::EdgeId| -> Vec<FaceId> {
        b.edge_fins(e)
            .map(|fin| b.loops[b.fins[fin].loop_].face)
            .collect()
    };
    let cap = b
        .faces()
        .find(|&f| {
            matches!(b.surfaces[b.faces[f].surface], Surface::Plane(_))
                && face_box(&b, f).min().y > 2.9
        })
        .expect("the far cap");
    let side = b
        .faces()
        .find(|&f| {
            matches!(b.surfaces[b.faces[f].surface], Surface::Cylinder(_))
                && b.edges().any(|e| {
                    let fs = faces_of(&b, e);
                    fs.contains(&f) && fs.contains(&cap)
                })
        })
        .expect("the far cylinder");
    let (seam, bend) = b
        .edges()
        .find_map(|e| {
            let fs = faces_of(&b, e);
            let other = *fs.iter().find(|&&g| g != side)?;
            (fs.len() == 2
                && fs.contains(&side)
                && matches!(b.surfaces[b.faces[other].surface], Surface::Torus(_)))
            .then_some((e, other))
        })
        .expect("the seam");
    let loose = Tolerance::new(tolerance).unwrap();
    let (start, end) = (b.edges[seam].start, b.edges[seam].end);
    b.edges[seam].tolerance = loose;
    b.vertices[start].tolerance = loose;
    b.vertices[end].tolerance = loose;
    assert_eq!(crate::check::check(&b), []);
    (b, cap, [side, bend], seam)
}

/// #1186 (plan 27.A): the cap's retry hands the seams it names to the
/// build. The bent rod's far cap moved 0.2 out, its cylinder's seam with
/// the bend at a tolerance of 5e-5 (slack 5e-4): held as it is, the seam
/// is certified within 1.81e-4, past the cap; certified to the cap, within
/// 4.52e-5. So the rung's build is refused past the cap, built once more
/// with that seam capped, and answers a body within the cap. A retry that
/// handed the build no seam, or a build that ignored them, would answer
/// `ToleranceTooLarge`, or run out of the room the test gives it.
#[test]
fn the_caps_retry_builds_with_its_seams_capped() {
    use super::{Build, Rung, attempt};
    use crate::intersect::{SeamKind, pcurve_certified};
    use crate::tol::TOLERANCE_CAP;
    const ROOM: u64 = 1 << 22;
    let (b, cap, [side, bend], seam) = loose_rod(5e-5);
    // unmetered: a unit test.
    let free = crate::work::Meter::free();
    // The twin is the shape it claims: each of the seam's pcurves is
    // certified past the cap against the slack, and within it against
    // the cap, as `known::branch` asks of them.
    let known = super::body::seam_for(&b, seam, (&b, side), (&b, bend), SeamKind::Frontier)
        .expect("the held seam");
    for (k, f) in [side, bend].into_iter().enumerate() {
        let surface = &b.surfaces[b.faces[f].surface];
        let (c2, map) = &known.pcurves[k];
        let bound = |target: f64| {
            pcurve_certified(
                surface,
                &known.curve,
                known.interval,
                c2,
                *map,
                target,
                &free,
            )
            .expect("a line pcurve is certified")
        };
        let slack = bound(10.0 * known.tolerance);
        assert!(slack > TOLERANCE_CAP, "{slack}");
        let capped = bound(TOLERANCE_CAP);
        assert!(capped <= TOLERANCE_CAP, "{capped}");
    }
    // The build, through its retry.
    let out = Rigid::translation(Vector3::new(0.0, 0.2, 0.0));
    let changes = Changes {
        motion: BTreeMap::from([(cap, Motion::Rigid(out))]),
        surface: BTreeMap::from([(cap, b.surfaces[b.faces[cap].surface].transformed(&out))]),
        ..Changes::default()
    };
    let changed = changes.motion.keys().copied().collect();
    let region = super::region::region(&b, &changed);
    // Rung 0's region: the cap and its cylinder. The bend is outside.
    assert!(region.faces.contains(&side) && !region.faces.contains(&bend));
    let bx = super::body::region_box(&b, &region, super::reach(&b, &changes));
    // The two builds spend 1,066,882 units. Under ROOM, a retry that
    // never capped its seam, and so retried without end, stops and fails.
    let w = crate::work::Work::unlimited();
    let m = crate::work::Meter::new(&w);
    let rung = m.capped_by(ROOM, || {
        attempt(K, &b, &changes, &region, &bx, 0, Build::Only, &m)
    });
    let built = match rung {
        Rung::Done(r) => r.expect("the capped build builds").0,
        other => panic!("{}", what(&other)),
    };
    assert_eq!(crate::check::check(&built), []);
    assert_eq!(built.faces().count(), b.faces().count());
    let worst = built
        .edges()
        .map(|e| built.edges[e].tolerance.get())
        .chain(built.vertices().map(|v| built.vertices[v].tolerance.get()))
        .fold(0.0, f64::max);
    assert!(worst <= TOLERANCE_CAP, "{worst}");
    // The seam keeps its edge, at no more than the cap's certificate.
    let Some(EntityId::Edge(kept)) = built.by_name(b.edges[seam].name) else {
        panic!("the seam's edge is gone");
    };
    assert!(built.edges[kept].tolerance.get() <= TOLERANCE_CAP);
}

/// #1824 (ryukei 36.D): a re-trim through its neutral wrap writes the
/// caller's run's recipes, bit for bit: raised tops, a fillet deleted and
/// a slot's far end deleted, through `retrim_with` and straight through
/// `retrim_within` under the caller's key. Kept names keep their input's
/// recipes (#2085).
#[test]
fn a_wrapped_retrim_writes_the_callers_recipes() {
    use crate::codec::{encode_body, encode_journal};
    let key = OpKey(0x36d0);
    // unmetered: a unit test
    let m = crate::work::Meter::free();
    let both = |b: &Body, changes: &Changes| {
        let w = super::retrim_with(key, b, changes, super::Narrow::AfterUncertain, &m).unwrap();
        let d =
            super::retrim_within(key, b, changes, super::Narrow::AfterUncertain, None, &m).unwrap();
        (w, d)
    };
    let b = block();
    let mut cases: Vec<(Body, Changes)> = [0.1, 0.2, 0.25, 0.4]
        .into_iter()
        .map(|h| (b.clone(), raised(&b, h)))
        .collect();
    let e = b
        .edges()
        .find(|&e| {
            let fs: Vec<FaceId> = b
                .edge_fins(e)
                .map(|fin| b.loops[b.fins[fin].loop_].face)
                .collect();
            fs.contains(&face_of(&b, FaceRole::PlusZ))
                && fs.contains(&face_of(&b, FaceRole::MinusY))
        })
        .unwrap();
    let (r, _) = crate::blend::blend(
        OpKey(0x13b8),
        &b,
        &[crate::blend::EdgeBlend {
            edge: b.edges[e].name,
            kind: crate::blend::BlendKind::Fillet { radius: 0.1 },
        }],
    )
    .unwrap();
    let ch = Changes {
        deleted: curved(&r).into_iter().collect(),
        ..Changes::default()
    };
    cases.push((r, ch));
    // A blind slot along x in the top, its far end deleted: its walls and
    // floor grow out through the +x side, which they split into pieces.
    let (slot, _) = primitive::block(OpKey(0x36d1), 0.6, 0.1, 0.25, &Rigid::IDENTITY).unwrap();
    let (s, _) = boolean(
        OpKey(0x36d2),
        BooleanOp::Subtract,
        &b,
        &[Tool {
            key: ToolKey(1),
            body: &slot,
            place: Rigid::translation(Vector3::new(0.1, 0.25, 0.25)),
        }],
    )
    .unwrap();
    let end = s
        .faces()
        .find(|&f| {
            let bx = crate::intersect::face_box(&s, f);
            (bx.min().x - 0.7).abs() < 1e-9 && (bx.max().x - 0.7).abs() < 1e-9
        })
        .expect("the slot's far end");
    let ch = Changes {
        deleted: [end].into_iter().collect(),
        ..Changes::default()
    };
    cases.push((s, ch));
    let (mut derived, mut kept) = (0, 0);
    for (k, (b, changes)) in cases.iter().enumerate() {
        let ((wb, wj), (db, dj)) = both(b, changes);
        assert_eq!(encode_journal(&wj), encode_journal(&dj), "case {k}");
        for n in db
            .faces()
            .map(|f| db.faces[f].name)
            .chain(db.edges().map(|e| db.edges[e].name))
            .chain(db.vertices().map(|v| db.vertices[v].name))
        {
            if b.by_name(n).is_none() {
                continue;
            }
            if let Some(want) = b.recipe(n) {
                assert_eq!(db.recipe(n), Some(want), "case {k}: {n} lost its recipe");
                kept += 1;
            }
        }
        derived += db
            .faces()
            .map(|f| db.faces[f].name)
            .chain(db.edges().map(|e| db.edges[e].name))
            .chain(db.vertices().map(|v| db.vertices[v].name))
            .filter(|&n| b.by_name(n).is_none() && db.recipe(n).is_some())
            .count();
        let recipes = |x: &Body| -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = x
                .faces()
                .map(|f| x.faces[f].name)
                .chain(x.edges().map(|e| x.edges[e].name))
                .chain(x.vertices().map(|v| x.vertices[v].name))
                .filter_map(|n| x.recipe(n).map(|r| (n.to_string(), r.to_string())))
                .collect();
            v.sort();
            v
        };
        assert_eq!(recipes(&wb), recipes(&db), "case {k}");
        assert_eq!(encode_body(&wb), encode_body(&db), "case {k}");
    }
    // Some made name carries a recipe, and some kept name keeps one, or
    // the test proves nothing.
    assert!(derived > 0, "{derived}");
    assert!(kept > 0, "{kept}");
}
