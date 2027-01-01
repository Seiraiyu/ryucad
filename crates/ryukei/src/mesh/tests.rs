use super::*;
use crate::geom::{Cylinder, Frame, Rigid, Surface, Vector3};
use crate::name::Derive;
use crate::name::OpKey;
use crate::primitive;
use crate::topo::Sense;
use core::f64::consts::PI;

/// The volume a closed mesh encloses (by the divergence theorem) and its
/// area.
fn volume_and_area(m: &BodyMesh) -> (f64, f64) {
    let (mut vol, mut area) = (0.0, 0.0);
    for [a, b, c] in m.welded_triangles() {
        let [a, b, c] = [a, b, c].map(|i| m.positions[i as usize].to_vector());
        vol += a.dot(b.cross(c)) / 6.0;
        area += (b - a).cross(c - a).length() / 2.0;
    }
    (vol, area)
}

fn tilted() -> Rigid {
    let axis = Vector3::new(1.0, 2.0, 3.0).normalize().unwrap();
    Rigid::translation(Vector3::new(10.0, -20.0, 30.0)).then_after(&Rigid::rotation(axis, 0.7))
}

/// Meshes a body, checks the mesh, and compares its volume with the
/// exact one: within the chord times the area.
fn sound(b: &Body, chord: f64, volume: f64, area: f64) -> BodyMesh {
    let m = tessellate(b, &MeshParams::new(chord, 0.3)).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(b, &m), Ok(()));
    let (v, a) = volume_and_area(&m);
    assert!((v - volume).abs() <= chord * area, "volume {v} vs {volume}");
    assert!(
        a <= area * (1.0 + 1e-9) && a >= area * 0.99,
        "area {a} vs {area}"
    );
    m
}

#[test]
fn every_primitive_meshes_soundly() {
    for at in [Rigid::IDENTITY, tilted()] {
        let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &at).unwrap().0;
        let m = sound(&b, 1e-3, 6.0, 22.0);
        // Twelve triangles.
        assert_eq!(m.triangles.len(), 12);
        let b = primitive::cylinder(OpKey(1), 1.0, 2.0, &at).unwrap().0;
        sound(&b, 1e-3, 2.0 * PI, 6.0 * PI);
        let b = primitive::cone(OpKey(1), 1.0, 2.0, &at).unwrap().0;
        let slant = 5.0f64.sqrt();
        sound(&b, 1e-3, 2.0 * PI / 3.0, PI * (1.0 + slant));
        let b = primitive::frustum(OpKey(1), 1.0, 0.5, 1.0, &at).unwrap().0;
        let side = PI * 1.5 * (1.0 + 0.25f64).sqrt();
        sound(&b, 1e-3, PI * (1.0 + 0.5 + 0.25) / 3.0, PI * 1.25 + side);
        let b = primitive::sphere(OpKey(1), 1.0, &at).unwrap().0;
        sound(&b, 1e-3, 4.0 * PI / 3.0, 4.0 * PI);
        let b = primitive::torus(OpKey(1), 2.0, 0.5, &at).unwrap().0;
        sound(
            &b,
            1e-3,
            2.0 * PI * PI * 2.0 * 0.25,
            4.0 * PI * PI * 2.0 * 0.5,
        );
    }
}

#[test]
fn every_point_is_on_its_face() {
    let b = primitive::torus(OpKey(1), 2.0, 0.5, &tilted()).unwrap().0;
    let m = tessellate(&b, &MeshParams::new(1e-3, 0.3)).unwrap();
    let s = b
        .surface(b.face(b.faces().next().unwrap()).unwrap().surface)
        .unwrap();
    for p in &m.positions {
        assert!(s.distance(*p) <= 1e-12);
    }
    // And the corner normals point out of the tube.
    for c in &m.corners {
        let p = m.positions[c.position as usize];
        let n = s.normal(c.uv.x, c.uv.y).unwrap();
        assert!(c.normal.get().dot(n.get()) > 0.999_999);
        assert!((s.point(c.uv.x, c.uv.y) - p).length() <= 1e-12);
    }
}

#[test]
fn finer_chords_give_more_triangles() {
    let b = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let coarse = tessellate(&b, &MeshParams::new(1e-2, 0.5)).unwrap();
    let fine = tessellate(&b, &MeshParams::new(1e-4, 0.5)).unwrap();
    assert!(fine.triangles.len() > 20 * coarse.triangles.len());
}

#[test]
fn faces_off_their_edges_are_reported() {
    let (mut b, _) = primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
    let side = b.faces().next().unwrap();
    let s = b.add_surface(Surface::Cylinder(
        Cylinder::new(Frame::WORLD, 1.01).unwrap(),
    ));
    crate::euler::set_surface(&mut b, side, s, Sense::Forward).unwrap();
    let m = tessellate(&b, &MeshParams::new(1e-3, 0.3)).unwrap();
    let edge = b.edges().next().unwrap();
    assert_eq!(
        m.faults,
        [FaceFault {
            face: side,
            kind: MeshFaultKind::EdgeOffSurface { edge }
        }]
    );
    // The two disks are still there; the side is a hole.
    assert_eq!(m.faces.len(), 2);
    let faults = check_mesh(&b, &m).unwrap_err();
    assert!(
        faults
            .iter()
            .all(|f| matches!(f, MeshCheckFault::OpenEdge { .. }))
    );
}

/// #796's review: only a face of no width may be meshed as no triangles
/// with its edges left as a slit. A face of a block whose triangles are
/// dropped (as welding or a pole's clean-up could) is a hole, and
/// `check_mesh` says so.
#[test]
fn a_face_meshed_as_no_triangles_is_a_hole_unless_it_has_no_width() {
    let b = primitive::block(OpKey(1), 4.0, 3.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut m = tessellate(&b, &MeshParams::new(1e-2, 0.5)).unwrap();
    assert_eq!(check_mesh(&b, &m), Ok(()));
    let gone = m.faces[0].triangles.clone();
    let n = gone.end - gone.start;
    m.triangles.drain(gone.start as usize..gone.end as usize);
    m.faces[0].triangles = gone.start..gone.start;
    for fm in &mut m.faces[1..] {
        fm.triangles = fm.triangles.start - n..fm.triangles.end - n;
    }
    let faults = check_mesh(&b, &m).unwrap_err();
    assert!(!faults.is_empty());
    assert!(
        faults
            .iter()
            .all(|f| matches!(f, MeshCheckFault::OpenEdge { .. }))
    );
}

#[test]
fn budgets_and_params() {
    let b = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let small = MeshParams {
        max_triangles: 100,
        ..MeshParams::new(1e-4, 0.5)
    };
    assert!(matches!(
        tessellate(&b, &small),
        Err(Error::MeshTooLarge { .. })
    ));
    assert_eq!(
        tessellate(&b, &MeshParams::new(0.0, 0.5)),
        Err(Error::InvalidMeshParams)
    );
}

#[test]
fn the_same_body_gives_the_same_mesh() {
    let b = primitive::cone(OpKey(1), 1.0, 2.0, &tilted()).unwrap().0;
    let p = MeshParams::new(1e-3, 0.3);
    assert_eq!(tessellate(&b, &p), tessellate(&b, &p));
}

#[test]
fn one_thread_or_many_gives_the_same_mesh() {
    let bodies = [
        primitive::torus(OpKey(1), 2.0, 0.5, &tilted()).unwrap().0,
        primitive::cylinder(OpKey(1), 1.0, 2.0, &tilted())
            .unwrap()
            .0,
    ];
    let p = MeshParams::new(1e-3, 0.3);
    for b in &bodies {
        let on = |n: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| tessellate(b, &p).unwrap())
        };
        assert_eq!(on(1), on(8));
    }
}

#[test]
fn runaway_requests_are_refused_before_meshing() {
    // A 1 m sphere at 1e-7 m would need about 10^8 triangles.
    let b = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let start = std::time::Instant::now();
    let r = tessellate(&b, &MeshParams::new(1e-7, 1.5));
    assert!(matches!(r, Err(Error::MeshTooLarge { triangles }) if triangles > 50_000_000));
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn a_cavity_meshes_pointing_into_itself() {
    let b = crate::topo::fixture::hollow_cube();
    // 27 less the hollow's 1; both shells' areas.
    sound(&b, 1e-3, 26.0, 6.0 * 9.0 + 6.0);
}

#[test]
fn an_empty_body_is_sound_and_meshes_to_nothing() {
    let b = Body::new();
    assert_eq!(crate::check::check(&b), []);
    let m = tessellate(&b, &MeshParams::new(1e-3, 0.3)).unwrap();
    assert!(m.positions.is_empty() && m.faults.is_empty());
    assert_eq!(m.welded_triangles().count(), 0);
    assert_eq!(check_mesh(&b, &m), Ok(()));
}

/// A body with the faces `off` killed, after making it a closed sheet.
fn opened(mut b: Body, key: OpKey, off: &[crate::name::FaceRole]) -> Body {
    use crate::name::{Name, Role};
    use crate::topo::EntityId;
    let s = b.shells().next().unwrap();
    crate::euler::mvsr(&mut b, s).unwrap();
    for &r in off {
        let Some(EntityId::Face(f)) = b.by_name(Name::derive(key, Role::Face(r), &[])) else {
            panic!("no {r:?}");
        };
        crate::euler::kfl(&mut b, f).unwrap();
    }
    b
}

#[test]
fn sheets_mesh_with_their_boundaries_open() {
    use crate::name::FaceRole;
    let key = OpKey(0x51);
    let (b, _) = primitive::block(key, 1.0, 0.6, 0.4, &Rigid::IDENTITY).unwrap();
    let open = opened(b, key, &[FaceRole::PlusZ]);
    let m = tessellate(&open, &MeshParams::new(1e-3, 0.3)).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(&open, &m), Ok(()));
    let (_, area) = volume_and_area(&m);
    assert!((area - 1.88).abs() < 1e-9, "{area}");
    let (c, _) = primitive::cylinder(key, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let band = opened(c, key, &[FaceRole::Top, FaceRole::Bottom]);
    let m = tessellate(&band, &MeshParams::new(1e-3, 0.3)).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(&band, &m), Ok(()));
    let (_, area) = volume_and_area(&m);
    assert!((area - 2.0 * PI * 0.3 * 0.5).abs() < 2e-3 * area, "{area}");
}

/// Issue #449: fillets' quarter rounds in a file whose cylinder's seam
/// lies a hair inside the face (an edge 15 nm past it) or a hair short of
/// it (a loop starting 1e-13 rad off it): cut at the seam, the face left
/// slivers its triangulation couldn't mark, and healing's shell facing
/// was refused uncertain. Here a block turned a radian about an axis, its
/// outer cylinder face given a copy of its surface whose seam sits close
/// to the face's start, or on it with the face's first edge moved 15 nm
/// past it, tolerant (the file's case, which the exact ones never hit).
#[test]
fn a_face_grazing_its_cylinders_seam_meshes() {
    use crate::geom::{Axis, Curve2, Line2, Point2, Point3};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, revolve};

    let pts = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0)];
    let segments = (0..4)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % 4]);
            let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let axis = Axis::new(Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0)).unwrap();
    let (base, _) = revolve(OpKey(1), &profile, axis, 0.0, 1.0).unwrap();
    let (face, c) = base
        .faces()
        .find_map(|f| match &base.surfaces[base.faces[f].surface] {
            Surface::Cylinder(c) if (c.radius() - 2.0).abs() < 1e-12 => Some((f, *c)),
            _ => None,
        })
        .unwrap();
    // Where the face starts on its cylinder.
    let fr = *Surface::Cylinder(c).frame().unwrap();
    let z = fr.z().get();
    let start = base
        .face_loops(face)
        .flat_map(|l| base.loop_fins(l).collect::<Vec<_>>())
        .map(|fin| {
            Surface::Cylinder(c)
                .project(base.vertices[base.start_of(fin)].point)
                .param
                .0
        })
        .map(|u| {
            if u > core::f64::consts::PI {
                u - core::f64::consts::TAU
            } else {
                u
            }
        })
        .fold(f64::INFINITY, f64::min);
    // `shift`: the face's first edge (and its vertices) moved that far
    // into the face across the seam, tolerant as a file's, the arcs ending
    // on the seam itself: the file's case.
    for (delta, shift) in [
        (7.5e-8, 0.0),
        (1.5e-4, 0.0),
        (-1e-13, 0.0),
        (-1e-9, 0.0),
        (-1.5e-4, 0.0),
        (0.0, 1.5e-8),
        (0.0, 1e-13),
    ] {
        let phi = start + delta;
        let (s, co) = (crate::math::sin(phi), crate::math::cos(phi));
        let x = fr.x().get() * co + z.cross(fr.x().get()) * s;
        let turned = Cylinder::new(Frame::new(fr.origin(), z, x).unwrap(), 2.0).unwrap();
        let mut b = base.clone();
        let id = b.add_surface(Surface::Cylinder(turned));
        let sense = b.faces[face].sense;
        crate::euler::set_surface(&mut b, face, id, sense).unwrap();
        if shift > 0.0 {
            let along = z.cross(x);
            let first = base
                .face_loops(face)
                .flat_map(|l| base.loop_fins(l).collect::<Vec<_>>())
                .map(|fin| b.fins[fin].edge)
                .find(|&e| {
                    matches!(b.curves[b.edges[e].curve], crate::geom::Curve::Line(_))
                        && (0..2).all(|i| {
                            let v = [b.edges[e].start, b.edges[e].end][i];
                            let u = Surface::Cylinder(c).project(b.vertices[v].point).param.0;
                            let u = if u > PI {
                                u - core::f64::consts::TAU
                            } else {
                                u
                            };
                            (u - start).abs() < 1e-9
                        })
                })
                .unwrap();
            let moved = Rigid::translation(along * shift);
            let curve = b.add_curve(b.curves[b.edges[first].curve].transformed(&moved));
            let interval = b.edges[first].interval;
            crate::euler::set_curve(&mut b, first, curve, interval).unwrap();
            let tol = crate::tol::Tolerance::new(3e-8).unwrap();
            for v in [b.edges[first].start, b.edges[first].end] {
                let p = b.vertices[v].point;
                crate::euler::set_point(&mut b, v, p + along * shift).unwrap();
                crate::euler::set_vertex_tolerance(&mut b, v, tol).unwrap();
            }
            let edges: Vec<_> = b.edges().collect();
            for e in edges {
                crate::euler::set_edge_tolerance(&mut b, e, tol).unwrap();
            }
        }
        crate::pcurve::fill(&mut b).unwrap();
        assert_eq!(sense, b.faces[face].sense);
        for chord in [1e-2, 1e-4] {
            let m = tessellate(&b, &MeshParams::new(chord, 0.5)).unwrap();
            assert!(
                m.faults.is_empty(),
                "{delta} {shift} at {chord}: {:?}",
                m.faults
            );
            assert_eq!(check_mesh(&b, &m), Ok(()));
        }
    }
}

/// A curved face whose tolerant arc's pcurve ends apart from the lines'
/// at their vertices (#465, the owner's files at mass's chord): the corner
/// triangle between them keeps its size however finely the arc is
/// sampled, and was asked for samples until the rounds ran out
/// (`BoundaryNotResolved`). Within the vertices' tube it is held to the
/// chord plus their tolerance, as the guarantee near tolerant edges says.
#[test]
fn a_tolerant_arcs_pcurve_ending_apart_meshes_at_a_fine_chord() {
    use crate::geom::{Axis, Curve, Curve2, Line2, Point2, Point3, Vector2};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, revolve};
    use crate::tol::Tolerance;

    let mm = 1e-3;
    let pts = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0)].map(|(x, y)| (x * mm, y * mm));
    let segments = (0..4)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % 4]);
            let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let axis = Axis::new(Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0)).unwrap();
    let (mut b, _) = revolve(OpKey(1), &profile, axis, 0.0, 1.0).unwrap();
    // The inner wall, 1 mm round, and its arc at y = 0.
    let face = b
        .faces()
        .find(|&f| match &b.surfaces[b.faces[f].surface] {
            Surface::Cylinder(c) => (c.radius() - mm).abs() < 1e-12,
            _ => false,
        })
        .unwrap();
    let fin = b
        .face_loops(face)
        .flat_map(|l| b.loop_fins(l).collect::<Vec<_>>())
        .find(|&fin| {
            let e = &b.edges[b.fins[fin].edge];
            matches!(b.curves[e.curve], Curve::Circle(_))
                && b.vertices[e.start].point.y.abs() < 1e-12
        })
        .unwrap();
    let edge = b.fins[fin].edge;
    let [t0, t1] = b.edges[edge].interval;
    // The arc's pcurve starts 0.05 rad round the wall: it misses the
    // line's end there by 50 µm, inside a tolerance of 80 µm, and a
    // triangle across that gap strays more than the chord from the wall.
    let shift = Vector2::new(0.05, 0.0);
    let (mut p, mut q) = (b.fin_uv(fin, t0).unwrap(), b.fin_uv(fin, t1).unwrap());
    if p.x < q.x {
        p = p + shift;
    } else {
        q = q + shift;
    }
    let curve = b.add_curve2(Curve2::Line2(Line2::through(p, q).unwrap()));
    let slope = p.distance(q) / (t1 - t0);
    crate::euler::set_pcurve(
        &mut b,
        fin,
        Some(crate::topo::Pcurve {
            curve,
            map: [-t0 * slope, slope],
        }),
    )
    .unwrap();
    let tol = Tolerance::new(8e-5).unwrap();
    crate::euler::set_edge_tolerance(&mut b, edge, tol).unwrap();
    for v in [b.edges[edge].start, b.edges[edge].end] {
        crate::euler::set_vertex_tolerance(&mut b, v, tol).unwrap();
    }
    let m = tessellate(&b, &MeshParams::new(1e-7, 0.05)).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(&b, &m), Ok(()));
}

/// A curved face whose tolerant line's pcurve runs microns inside the
/// face from the corners its arcs end at (#483, an owner's file at mass's
/// chord: a healed vertex a few microns off). The vertex took the line's
/// pcurve start, so the arcs' last samples ran past it and their polyline
/// crossed the line's (`BadDomain`); at a tolerant vertex it takes the
/// arriving pcurve's end where that is nearer.
#[test]
fn a_tolerant_lines_pcurve_inside_its_arcs_ends_meshes() {
    use crate::geom::{Axis, Curve, Curve2, Line2, Point2, Point3, Vector2};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, revolve};
    use crate::tol::Tolerance;

    let mm = 1e-3;
    let pts = [(1.0, 0.0), (2.0, 0.0), (2.0, 1.0), (1.0, 1.0)].map(|(x, y)| (x * mm, y * mm));
    let segments = (0..4)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % 4]);
            let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let axis = Axis::new(Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0)).unwrap();
    let (mut b, _) = revolve(OpKey(1), &profile, axis, 0.0, 1.0).unwrap();
    // The inner wall, 1 mm round, and its two lines along the axis.
    let face = b
        .faces()
        .find(|&f| match &b.surfaces[b.faces[f].surface] {
            Surface::Cylinder(c) => (c.radius() - mm).abs() < 1e-12,
            _ => false,
        })
        .unwrap();
    let lines: Vec<_> = b
        .face_loops(face)
        .flat_map(|l| b.loop_fins(l).collect::<Vec<_>>())
        .filter(|&fin| matches!(b.curves[b.edges[b.fins[fin].edge].curve], Curve::Line(_)))
        .collect();
    assert_eq!(lines.len(), 2);
    let u = |fin| {
        let [t0, _] = b.edges[b.fins[fin].edge].interval;
        b.fin_uv(fin, t0).unwrap().x
    };
    let (fin, other) = (lines[0], lines[1]);
    let edge = b.fins[fin].edge;
    let [t0, t1] = b.edges[edge].interval;
    // The line's pcurve lies 0.02 rad (20 µm) inside the face, a
    // nanometre past the arcs' heights at its ends, inside a tolerance of
    // 30 µm: the arcs' last samples lie beyond it.
    let inward = 0.02 * (u(other) - u(fin)).signum();
    let (p, q) = (b.fin_uv(fin, t0).unwrap(), b.fin_uv(fin, t1).unwrap());
    let along = (q - p) * (1e-9 / p.distance(q));
    let (p, q) = (
        p + Vector2::new(inward, 0.0) - along,
        q + Vector2::new(inward, 0.0) + along,
    );
    let curve = b.add_curve2(Curve2::Line2(Line2::through(p, q).unwrap()));
    let slope = p.distance(q) / (t1 - t0);
    crate::euler::set_pcurve(
        &mut b,
        fin,
        Some(crate::topo::Pcurve {
            curve,
            map: [-t0 * slope, slope],
        }),
    )
    .unwrap();
    let tol = Tolerance::new(3e-5).unwrap();
    crate::euler::set_edge_tolerance(&mut b, edge, tol).unwrap();
    for v in [b.edges[edge].start, b.edges[edge].end] {
        crate::euler::set_vertex_tolerance(&mut b, v, tol).unwrap();
    }
    for chord in [1e-6, 1e-7] {
        let m = tessellate(&b, &MeshParams::new(chord, 0.05)).unwrap();
        assert_eq!(m.faults, [], "at a chord of {chord}");
        assert_eq!(check_mesh(&b, &m), Ok(()));
    }
}

#[test]
fn a_face_with_inner_points_still_reports_inverted_triangles() {
    let b = crate::primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut m = tessellate(&b, &MeshParams::new(1e-2, 0.5)).unwrap();
    let t = m.faces[0].triangles.start as usize;
    m.triangles[t].swap(1, 2);
    let faults = check_mesh(&b, &m).unwrap_err();
    assert!(
        faults
            .iter()
            .any(|f| matches!(f, MeshCheckFault::Inverted { .. })),
        "{faults:?}"
    );
}

/// A fold of a face whose every corner lies on an edge: an L-shaped
/// cap's diagonal flipped across its non-convex quad keeps every edge
/// used once each way, so only the winding catches it. Such a face is no
/// sliver, and still reports `Inverted`.
#[test]
fn a_folded_cap_with_every_corner_on_an_edge_reports_inverted() {
    use crate::geom::{Curve2, Line2, Point2};
    use crate::predicates::{Sign, orient2d};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let l = [
        (0.0, 0.0),
        (3.0, 0.0),
        (3.0, 1.0),
        (1.0, 1.0),
        (1.0, 2.0),
        (0.0, 2.0),
    ];
    let segments = (0..l.len())
        .map(|i| {
            let (p, q) = (l[i], l[(i + 1) % l.len()]);
            let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let p = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let b = extrude(OpKey(1), &p, Vector3::new(0.0, 0.0, 1.0), 0.0, 1.0)
        .unwrap()
        .0;
    let m = tessellate(&b, &MeshParams::new(1e-2, 0.3)).unwrap();
    assert_eq!(check_mesh(&b, &m), Ok(()));
    let mut folds = 0;
    for fm in m.faces.iter().filter(|fm| fm.corners.len() == 6) {
        let want = if b.face(fm.face).unwrap().sense == Sense::Reversed {
            Sign::Negative
        } else {
            Sign::Positive
        };
        let ts: Vec<usize> = fm.triangles.clone().map(|t| t as usize).collect();
        for (i, &s) in ts.iter().enumerate() {
            for &t in &ts[i + 1..] {
                // Triangles (a, b, c) and (b, a, d) across a b become
                // (c, a, d) and (d, b, c).
                let Some(([a, bb, c], d)) = (0..3).find_map(|r| {
                    let x = m.triangles[s];
                    let x = [x[r], x[(r + 1) % 3], x[(r + 2) % 3]];
                    let y = m.triangles[t];
                    (0..3)
                        .find(|&k| y[k] == x[1] && y[(k + 1) % 3] == x[0])
                        .map(|k| (x, y[(k + 2) % 3]))
                }) else {
                    continue;
                };
                let mut f = m.clone();
                f.triangles[s] = [c, a, d];
                f.triangles[t] = [d, bb, c];
                let uv = |k: u32| f.corners[k as usize].uv;
                let folded = [[c, a, d], [d, bb, c]]
                    .iter()
                    .any(|&[x, y, z]| orient2d(uv(x), uv(y), uv(z)) != want);
                if !folded {
                    continue;
                }
                folds += 1;
                let faults = check_mesh(&b, &f).unwrap_err();
                assert!(
                    faults.iter().any(
                        |e| matches!(e, MeshCheckFault::Inverted { face, .. } if *face == fm.face)
                    ),
                    "{faults:?}"
                );
            }
        }
    }
    assert!(folds >= 2, "{folds}");
}

/// A thin fold of a face drawn from its domain: a cap with a large hole,
/// meshed so fine that each of the hole's segments turns under 7°, with
/// the diagonal flipped between three consecutive samples of the hole
/// and a point across the cap. The triangle on those three samples lies
/// in the hole, inverted, every edge still used once each way, and its
/// height is under 1/32 of its longest side (about a quarter of the
/// angle a segment turns), so only knowing which faces are strips keeps
/// it reported.
#[test]
fn a_folded_cap_with_a_large_hole_reports_inverted() {
    use crate::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
    use crate::predicates::{Sign, orient2d};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::collections::BTreeMap;
    let s = 1.1;
    let square = [(-s, -s), (s, -s), (s, s), (-s, s)];
    let outer = (0..4)
        .map(|i| {
            let (p, q) = (square[i], square[(i + 1) % 4]);
            let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0), true).unwrap();
    let hole = Segment {
        key: SegmentKey(20),
        curve: Curve2::Circle2(Circle2::new(f, 1.0).unwrap()),
        t0: 0.0,
        t1: 2.0 * PI,
    };
    let p = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![
            Loop {
                key: LoopKey(1),
                segments: outer,
            },
            Loop {
                key: LoopKey(2),
                segments: vec![hole],
            },
        ],
    })
    .unwrap();
    let b = extrude(OpKey(1), &p, Vector3::new(0.0, 0.0, 1.0), 0.0, 1.0)
        .unwrap()
        .0;
    // A segment turning θ = √(8 chord / r) ≈ 0.089 rad, about 5°.
    let m = tessellate(&b, &MeshParams::new(1e-3, 0.3)).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(&b, &m), Ok(()));
    // Consecutive samples of the hole's edge, by position.
    let next: BTreeMap<(u32, u32), u32> = m
        .edges
        .iter()
        .filter(|p| {
            let e = b.edge(p.edge).unwrap();
            matches!(b.curve(e.curve), Some(crate::geom::Curve::Circle(_)))
        })
        .flat_map(|p| p.positions.windows(3).map(|w| ((w[0], w[1]), w[2])))
        .collect();
    assert!(!next.is_empty());
    let on_edges: std::collections::BTreeSet<u32> = m
        .edges
        .iter()
        .flat_map(|p| p.positions.iter().copied())
        .collect();
    let mut folds = 0;
    for fm in m.faces.iter().filter(|fm| !fm.strip) {
        let want = if b.face(fm.face).unwrap().sense == Sense::Reversed {
            Sign::Negative
        } else {
            Sign::Positive
        };
        let pos = |k: u32| m.corners[k as usize].position;
        // Each directed corner edge's triangle.
        let mut by_edge: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for t in fm.triangles.clone() {
            let x = m.triangles[t as usize];
            for r in 0..3 {
                by_edge.insert((x[r], x[(r + 1) % 3]), t as usize);
            }
        }
        for t in fm.triangles.clone() {
            let t = t as usize;
            let x = m.triangles[t];
            for r in 0..3 {
                // Triangles (a, b, d) and (b, a, c) across a b become
                // (a, c, d)... only the one on three consecutive samples
                // of the hole is wanted: (c, b, a) with c, b, a
                // consecutive, or the same the other way.
                let (a, bb, d) = (x[r], x[(r + 1) % 3], x[(r + 2) % 3]);
                let Some(&u) = by_edge.get(&(bb, a)) else {
                    continue;
                };
                let y = m.triangles[u];
                let k = (0..3).find(|&k| y[k] == bb).unwrap();
                let c = y[(k + 2) % 3];
                // The new triangles: (d, a, c) and (c, bb, d).
                let thin = [[d, a, c], [c, bb, d]].into_iter().find(|&[x0, x1, x2]| {
                    let [p0, p1, p2] = [x0, x1, x2].map(pos);
                    let consecutive = |p, q, r| next.get(&(p, q)) == Some(&r);
                    (consecutive(p0, p1, p2)
                        || consecutive(p1, p2, p0)
                        || consecutive(p2, p0, p1)
                        || consecutive(p2, p1, p0)
                        || consecutive(p0, p2, p1)
                        || consecutive(p1, p0, p2))
                        && orient2d(
                            m.corners[x0 as usize].uv,
                            m.corners[x1 as usize].uv,
                            m.corners[x2 as usize].uv,
                        ) != want
                });
                let Some(thin) = thin else {
                    continue;
                };
                // The fold the old excuse let through: a sliver on a face
                // whose every corner lies on an edge.
                let [p0, p1, p2] = thin.map(|k| m.positions[pos(k) as usize]);
                let longest2 = (p1 - p0)
                    .dot(p1 - p0)
                    .max((p2 - p1).dot(p2 - p1))
                    .max((p0 - p2).dot(p0 - p2));
                let ratio = (p1 - p0).cross(p2 - p0).length() / longest2;
                assert!(ratio <= 1.0 / 32.0, "{ratio}");
                let all_on_edges = m.corners[fm.corners.start as usize..fm.corners.end as usize]
                    .iter()
                    .all(|c| on_edges.contains(&c.position));
                assert!(all_on_edges);
                let mut f = m.clone();
                f.triangles[t] = [d, a, c];
                f.triangles[u] = [c, bb, d];
                let faults = check_mesh(&b, &f).unwrap_err();
                assert!(
                    faults.iter().any(
                        |e| matches!(e, MeshCheckFault::Inverted { face, .. } if *face == fm.face)
                    ),
                    "{faults:?}"
                );
                assert!(
                    !faults
                        .iter()
                        .any(|e| !matches!(e, MeshCheckFault::Inverted { .. })),
                    "only the winding catches a fold: {faults:?}"
                );
                folds += 1;
            }
        }
    }
    assert!(folds >= 2, "{folds}");
}

/// A face range that runs backwards is out of range, not a panic.
#[test]
fn a_backward_face_range_is_out_of_range() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let m = tessellate(&b, &MeshParams::new(1e-2, 0.3)).unwrap();
    let mut c = m.clone();
    let s = c.faces[1].corners.start;
    c.faces[1].corners = s..s - 1;
    assert_eq!(
        check_mesh(&b, &c),
        Err(vec![MeshCheckFault::IndexOutOfRange])
    );
    let mut t = m.clone();
    let s = t.faces[1].triangles.start;
    t.faces[1].triangles = s..s - 1;
    assert_eq!(
        check_mesh(&b, &t),
        Err(vec![MeshCheckFault::IndexOutOfRange])
    );
}

/// The triangles of face `f` in `m`, each as its three corners' points.
fn face_triangles(m: &BodyMesh, f: FaceId) -> Vec<[Point3; 3]> {
    let Some(fm) = m.faces.iter().find(|x| x.face == f) else {
        return Vec::new();
    };
    m.triangles[fm.triangles.start as usize..fm.triangles.end as usize]
        .iter()
        .map(|t| t.map(|k| m.positions[m.corners[k as usize].position as usize]))
        .collect()
}

/// #1498: a face meshed alone ([`tessellate_faces_in`]) is the whole
/// body's mesh of that face, triangle for triangle, where no face asks
/// its edges for more samples: its edges are sampled from the geometry
/// of every face they bound, as the whole mesh samples them. A cylinder
/// cut by a ball (a curved neighbour on each side of the shared edges),
/// at two chords.
#[test]
fn a_face_meshed_alone_is_the_whole_meshs_face() {
    let key = OpKey::from_bytes(b"alone");
    let rod = primitive::cylinder(key, 1.0, 4.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let ball = primitive::sphere(key, 0.8, &Rigid::translation(Vector3::new(0.9, 0.0, 4.0)))
        .unwrap()
        .0;
    let tool = crate::boolean::Tool {
        key: crate::boolean::ToolKey(1),
        body: &ball,
        place: Rigid::IDENTITY,
    };
    let b = crate::boolean::boolean(key, crate::boolean::BooleanOp::Subtract, &rod, &[tool])
        .unwrap()
        .0;
    for chord in [1e-2, 1e-3] {
        let params = MeshParams::new(chord, 0.3);
        let whole = tessellate(&b, &params).unwrap();
        assert_eq!(whole.faults, []);
        for f in b.faces() {
            let alone = crate::work::run(&Work::unlimited(), |m| {
                tessellate_faces_in(&b, &[f], &params, m)
            })
            .unwrap();
            assert_eq!(alone.faults, [], "{f:?}");
            assert_eq!(alone.faces.len(), 1);
            assert_eq!(
                face_triangles(&alone, f),
                face_triangles(&whole, f),
                "{f:?} at {chord}"
            );
        }
    }
}

#[test]
fn a_domain_is_charged_by_its_points_once_halving_starts() {
    // #1602: past `HALVE_AFTER` a face's boundary samples double each
    // round, and its domain is built again from all of them.
    let edge = <EdgeId as crate::topo::Id>::from_index(0);
    let ring: Vec<domain::LoopPoint> = (0..1000)
        .map(|k| domain::LoopPoint {
            uv: Point2::new(k as f64, 0.0),
            anchor: Anchor::Free,
            seg: (edge, 0.0, 1.0),
        })
        .collect();
    let loops = Loops {
        rings: vec![ring],
        lone: Vec::new(),
    };
    let w = Work::default();
    let m = Meter::new(&w);
    assert!(charge_domain(&m, &loops, HALVE_AFTER - 1));
    assert_eq!(m.spent(), 0);
    assert!(charge_domain(&m, &loops, HALVE_AFTER));
    assert_eq!(m.spent(), 1000);
    let w = Work::default().with_budget(999);
    let m = Meter::new(&w);
    assert!(!charge_domain(&m, &loops, HALVE_AFTER));
    assert!(m.halted());
}

/// A cylinder's side (r 0.5, h 1) at `chord`: its domain built in order
/// (`Some(false)`), in a batch (`Some(true)`) or as the size decides
/// (`None`), and refined; the domain, the number of points it was built
/// from, and whether refinement finished clean.
fn side_domain(chord: f64, batch: Option<bool>) -> (domain::Domain, usize, bool) {
    use crate::mesh::domain::{Anchor, Domain, gather};
    use crate::mesh::edge::discretize;
    use crate::mesh::edge::tests::{geoms, targets};
    use crate::mesh::refine::refine;
    let (b, _) = primitive::cylinder(OpKey(1), 0.5, 1.0, &Rigid::IDENTITY).unwrap();
    let g = geoms(&b);
    let t = targets(chord, 0.3);
    let mut samples = vec![None; b.edges.slot_count()];
    for e in b.edges() {
        samples[e.index()] = Some(discretize(&b, e, &g, &t, &[]));
    }
    let fixed = |a: Anchor| match a {
        Anchor::Vertex(v) => b.vertices[v].point,
        Anchor::Sample(e, k) => samples[e.index()].as_ref().unwrap().points[k as usize],
        Anchor::Free => unreachable!(),
    };
    let f = b
        .faces()
        .find(|&f| matches!(g[f.index()].as_ref().unwrap().surface, Surface::Cylinder(_)))
        .unwrap();
    let geom = g[f.index()].as_ref().unwrap();
    Domain::force_batch(batch);
    let built = Domain::new(geom, &gather(&b, geom, &samples));
    Domain::force_batch(None);
    let mut d = built.unwrap();
    let n = d.cdt.point_count();
    let r = refine(&mut d, geom, &t, &fixed, 10_000_000, &[]);
    d.cdt.validate();
    (d, n, r.stop.is_none() && r.requests.is_empty())
}

/// Each triangle's corners from its least id, sorted, with whether it is
/// inside the face.
fn domain_triangles(d: &domain::Domain) -> Vec<([u32; 3], bool)> {
    let mut set: Vec<_> = (0..d.cdt.triangle_count() as u32)
        .map(|t| {
            let c = d.cdt.corners(t);
            let k = (0..3).min_by_key(|&i| c[i]).unwrap();
            ([c[k], c[(k + 1) % 3], c[(k + 2) % 3]], d.inside[t as usize])
        })
        .collect();
    set.sort_unstable();
    set
}

/// ryukei 36.F (#1810): a face with more than `BRIO_FROM` points builds
/// its domain in a batch, coarse to fine. Its vertices, its triangles
/// after the segments and its inside marks are the ones the in-order
/// build makes; refinement may number its Steiner points otherwise, but
/// both are clean and within 1 % of each other.
#[test]
fn a_large_faces_domain_is_its_in_order_domain() {
    let chord = 2e-7;
    let (one, n, clean_one) = side_domain(chord, Some(false));
    assert!(n > domain::BRIO_FROM, "{n} points");
    let (batch, _, clean_batch) = side_domain(chord, Some(true));
    assert!(clean_one && clean_batch);
    // Before refinement: rebuild without refining to compare the domains.
    let built = |batch| {
        use crate::mesh::domain::{Domain, gather};
        use crate::mesh::edge::discretize;
        use crate::mesh::edge::tests::{geoms, targets};
        let (b, _) = primitive::cylinder(OpKey(1), 0.5, 1.0, &Rigid::IDENTITY).unwrap();
        let g = geoms(&b);
        let t = targets(chord, 0.3);
        let mut samples = vec![None; b.edges.slot_count()];
        for e in b.edges() {
            samples[e.index()] = Some(discretize(&b, e, &g, &t, &[]));
        }
        let f = b
            .faces()
            .find(|&f| matches!(g[f.index()].as_ref().unwrap().surface, Surface::Cylinder(_)))
            .unwrap();
        let geom = g[f.index()].as_ref().unwrap();
        Domain::force_batch(Some(batch));
        let d = Domain::new(geom, &gather(&b, geom, &samples));
        Domain::force_batch(None);
        let d = d.unwrap();
        d.cdt.validate();
        (
            d.uv.iter()
                .map(|p| [p.x.to_bits(), p.y.to_bits()])
                .collect::<Vec<_>>(),
            domain_triangles(&d),
        )
    };
    assert_eq!(built(true), built(false));
    let count = |d: &domain::Domain| d.inside.iter().filter(|&&i| i).count() as f64;
    let (a, b) = (count(&one), count(&batch));
    assert!((a - b).abs() <= 0.01 * a, "{a} vs {b} triangles");
}

/// ryukei 36.F (#1810): a face below `BRIO_FROM` builds exactly as it
/// did before batches: its domain's triangles, slot by slot, hash to the
/// figure taken before the change.
#[test]
fn a_small_face_is_built_as_before() {
    let (d, n, clean) = side_domain(2e-3, None);
    assert!(clean && n < domain::BRIO_FROM, "{n} points");
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for t in 0..d.cdt.triangle_count() as u32 {
        for v in d.cdt.corners(t) {
            h = (h ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    for p in &d.uv {
        for x in [p.x, p.y] {
            h = (h ^ x.to_bits()).wrapping_mul(0x0100_0000_01b3);
        }
    }
    assert_eq!(h, 0xa0a1_a0e3_7b4d_97db, "{h:#x}");
}

/// #1843: a local round adds to an edge's samples where it was asked and
/// drops none.
#[test]
fn a_local_round_keeps_every_sample() {
    let params = [0.0, 0.25, 0.5, 1.0];
    let mut got = quartered(&params, [0.3, 0.75].into_iter());
    got.sort_by(f64::total_cmp);
    let want = [
        0.0, 0.25, 0.3125, 0.375, 0.4375, 0.5, 0.625, 0.75, 0.875, 1.0,
    ];
    assert_eq!(got, want);
    // Nothing is cut outside the edge.
    assert_eq!(quartered(&params, [-1.0, 1.0].into_iter()), params);
}

/// #1843: where the local rounds don't settle, the mesh is the one the
/// halving all along makes without them, bit for bit.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn local_rounds_that_dont_settle_leave_no_trace() {
    let bytes = ryukei_testkit::thin_walls::thin_walls_bytes(20, 1e-5);
    let b = crate::codec::decode_body(&bytes).unwrap();
    let params = MeshParams::new(5e-6, 8f64.to_radians());
    let run = |local: usize| {
        let work = Work::unlimited();
        let out = crate::work::run(&work, |m| {
            tessellate_on(&b, &params, None, [ROUNDS, local], true, m)
        });
        (out.unwrap(), work.spent())
    };
    let ((halved, turns), alone) = run(0);
    for local in [1, 2] {
        let ((mesh, t), spent) = run(local);
        assert!(spent > alone, "{local} local rounds ran: {spent} {alone}");
        assert_eq!(mesh, halved, "{local}");
        let bits = |t: &[f64]| t.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&t), bits(&turns), "{local}");
    }
    let ((settled, _), spent) = run(LOCAL_ROUNDS);
    assert!(settled.faults.is_empty() && spent < alone);
    assert!(settled.triangles.len() * 10 < halved.triangles.len());
}

/// Half a cone whose two rulings stop short of the apex their vertex is
/// at, inside that vertex's tolerance, as a cut placed to rounding leaves
/// them (#2311's cuts): nearer than the resolution a sample is on the
/// apex's row; farther, the face had no region (`BadDomain`) until its
/// second try took the edge's end to the row its vertex is on. Farther
/// than the edge's own tolerance allows, the fault still says so.
#[test]
fn rulings_that_stop_short_of_their_apex_mesh() {
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use crate::tol::{LINEAR_RESOLUTION, Tolerance};

    let (r, h) = (0.01, 0.1);
    let (cone, _) = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
    let (block, _) = primitive::block(OpKey(2), 0.1, 0.1, 0.4, &Rigid::IDENTITY).unwrap();
    let tool = Tool {
        key: ToolKey(1),
        body: &block,
        place: Rigid::translation(Vector3::new(0.0, -0.05, -0.1)),
    };
    let (half, _) = boolean(OpKey(3), BooleanOp::Subtract, &cone, &[tool]).unwrap();
    let apex = crate::geom::Point3::new(0.0, 0.0, h);
    let tip = half
        .vertices()
        .find(|&v| half.vertices[v].point.distance(apex) < 1e-6)
        .unwrap();
    let tolerance = 1e-6;
    let short = |gap: f64| {
        let mut b = half.clone();
        b.vertices[tip].point = apex;
        b.vertices[tip].tolerance = Tolerance::new(tolerance).unwrap();
        let edges: Vec<EdgeId> = b.edges().collect();
        let mut moved = 0;
        for e in edges {
            for end in [0, 1] {
                let v = [b.edges[e].start, b.edges[e].end][end];
                if v != tip {
                    continue;
                }
                // Along the ruling, by its own unit direction.
                let c = b.curves[b.edges[e].curve].clone();
                let [t0, t1] = b.edges[e].interval;
                let (at, way) = if end == 0 { (t0, 1.0) } else { (t1, -1.0) };
                let on = at - way * c.point(at).distance(apex);
                assert!(c.point(on).distance(apex) < 1e-12);
                b.edges[e].interval[end] = on + way * gap;
                moved += 1;
            }
        }
        assert_eq!(moved, 2);
        assert_eq!(crate::check::check(&b), []);
        b
    };
    let volume = PI * r * r * h / 6.0;
    for gap in [0.0, 0.5, 0.9, 0.99, 1.01, 1.1, 1.5].map(|k| k * LINEAR_RESOLUTION) {
        for chord in [1e-3, 1e-5] {
            let b = short(gap);
            let m = tessellate(&b, &MeshParams::new(chord, 0.3)).unwrap();
            assert_eq!(m.faults, [], "{gap:e} short");
            check_mesh(&b, &m).unwrap();
            let got = volume_and_area(&m).0;
            assert!((got - volume).abs() < 0.02 * volume, "{gap:e}: {got}");
        }
    }
    let m = tessellate(&short(5e-7), &MeshParams::new(1e-3, 0.3)).unwrap();
    let kinds: Vec<_> = m.faults.iter().map(|f| &f.kind).collect();
    assert!(
        !kinds.is_empty()
            && kinds
                .iter()
                .all(|k| matches!(k, MeshFaultKind::EdgeOffSurface { .. })),
        "{kinds:?}"
    );
}

/// #2459: a boolean's check that its cones' tips mesh passes over a face
/// the first estimate calls too large, whatever a closer one says, so it
/// refuses nothing it built before there was one. Blend seed 267's ruled
/// face is estimated at a hundred times its triangles at 0.14 mm.
#[test]
fn faces_asked_whether_they_mesh_are_estimated_once() {
    let bytes = include_bytes!("../../tests/data/race-482.body");
    let b = crate::codec::decode_body(bytes).unwrap();
    let faces: Vec<FaceId> = b.faces().collect();
    let params = MeshParams::new(1.4e-4, 0.15);
    let r = crate::work::run(&Work::unlimited(), |m| {
        faces_mesh_in(&b, &faces, &params, m)
    });
    assert!(matches!(r, Err(Error::MeshTooLarge { .. })), "{r:?}");
}

/// #2673: a cancel during the estimate waits for the patch in hand and no
/// more, in the closer estimate too. Every face was estimated before it
/// was seen, seconds on a part of large spline faces. Counted, never
/// timed: the flag is set as the `at`th patch is bounded, and that is the
/// last one.
#[test]
fn an_estimate_stops_at_the_patch_in_hand() {
    use crate::geom::nurbs::watch;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let bytes = include_bytes!("../../tests/data/race-482.body");
    let b = crate::codec::decode_body(bytes).unwrap();
    let faces: Vec<FaceId> = b.faces().collect();
    let params = MeshParams::new(1.4e-4, 0.15);
    let targets = params.targets().unwrap();
    let mut geoms: Vec<Option<FaceGeom>> = vec![None; b.faces.slot_count()];
    for &f in &faces {
        geoms[f.index()] = Some(FaceGeom::new(&b, f, &targets));
    }
    let boxes = boxes(&faces, &geoms, &[]);
    type Estimate = fn(&[EstimateBox], &MeshParams, &Meter) -> u64;
    for (name, estimate) in [
        ("estimate", estimate as Estimate),
        ("closer_estimate", closer_estimate),
    ] {
        let run = |at: usize| {
            let flag = Arc::new(AtomicBool::new(false));
            let w = Work::unlimited().with_cancel(&flag);
            let m = Meter::new(&w);
            let n = watch::count(at, &flag, || {
                estimate(&boxes, &params, &m);
            });
            (n, m.halted())
        };
        let (all, halted) = run(usize::MAX);
        assert!(!halted && all > 1000, "{name}: {all} patches");
        for at in (1..all).step_by(all / 20 + 1) {
            assert_eq!(run(at), (at, true), "{name}, cancelled at {at} of {all}");
        }
    }
}
