//! Meshes that once took far longer than they should.

use ryukei::Error;
use ryukei::mesh::{MeshParams, check_mesh, tessellate, tessellate_faces_with};

/// Issue #288: one of the race's bodies (three faces, healed from the
/// race's STEP file) took 112 s and 1,423,372 triangles at a chord of 1 mm
/// and 15 degrees, where its neighbours take tens of milliseconds and
/// tens of thousands.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn the_race_s_slow_body_meshes_to_tens_of_thousands_of_triangles() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/race-slow.body"),
    )
    .unwrap();
    let body = ryukei::codec::decode_body(&bytes).unwrap();
    let m = tessellate(&body, &MeshParams::new(1e-3, 15f64.to_radians())).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(&body, &m).unwrap();
    let n = m.welded_triangles().count();
    assert!(n < 100_000, "{n} triangles");
}

/// Issue #367: a refolded bracket drilled across its bend line, read
/// back from STEP, whose hole's wall is a bent surface's NURBS form:
/// curved round the hole, straight to within rounding through the sheet
/// a millimetre thick. The stretched plane (#288) shortened that short,
/// straight direction 2¹⁸ times, and at the chord `measure::mass` meshes
/// at (a hundred-thousandth of the body) the wall never finished; at a
/// thousandth it took 86,848 triangles, against 342 unstretched.
#[test]
fn a_refolded_bent_wall_meshes() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/refolded-bent-wall.body"),
    )
    .unwrap();
    let body = ryukei::codec::decode_body(&bytes).unwrap();
    // A thousandth of the body's size: the finer chord is ryustep's
    // `a_refolded_body_with_a_bent_wall_comes_back`, a minute and a half
    // in a debug build.
    let m = tessellate(
        &body,
        &MeshParams::new(0.031_575_306_807_693_89 * 1e-3, 0.3),
    )
    .unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(&body, &m).unwrap();
    let n = m.welded_triangles().count();
    assert!(n < 5_000, "{n} triangles");
}

/// Issue #360: boolean seed 78 of `sheet_props` (a cone with a plane, and
/// a lens of two sphere faces meeting on one circle, 5.64 m across) left
/// its first sphere face out as `RefinementStalled` at a chord of 5e-5 m
/// and of 4.9749e-5 m, a narrow band the lens sewn back alone was measured
/// in, so `measure::properties` refused it. It meshes at both, and the
/// lens is measured.
#[test]
fn boolean_seed_78s_lens_meshes_in_the_band_that_stalled() {
    use ryukei::heal::{SewOptions, sew};
    use ryukei::measure::{Entity, properties};
    use ryukei::name::OpKey;
    let hex = "fce7f6f881da1db1521767ab613cb24598932c3fe8bae0e8e09669d06beaa0d7\
               33e62f6806564c185b52da58da129f2fa4ec3e2251d519fb86afc562404c0156\
               08df37a94c794773e2bdfc4520a5131b132b776e8262a829328e5daf85a62bf5";
    let data: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let case = ryukei_testkit::boolean_bytes::boolean_case(&data).unwrap();
    let (body, _) =
        ryukei::boolean::boolean(OpKey(9), case.op, &case.target, &case.tools()).unwrap();
    for chord in [5.0e-5, 4.9749371855331e-5] {
        let m = tessellate(&body, &MeshParams::new(chord, 0.05)).unwrap();
        assert_eq!(m.faults, [], "at {chord}");
        check_mesh(&body, &m).unwrap();
    }
    // The lens: the first shell's two sphere faces, sewn back alone.
    let shell = body.shells().next().unwrap();
    let sheets: Vec<_> = body
        .shell_faces(shell)
        .map(|f| {
            ryukei::sheet::extract(OpKey(10), &body, &[body.face(f).unwrap().name])
                .unwrap()
                .0
        })
        .collect();
    assert_eq!(sheets.len(), 2);
    let (lens, _) = sew(OpKey(11), &sheets, &SewOptions::default()).unwrap();
    assert_eq!(lens.len(), 1);
    properties(&lens[0], Entity::Body).unwrap();
}

/// Blend seed 267's ruled chamfer (1,240 spans, its rails nearly meeting
/// in places) meshes in a few thousand triangles at a hundredth of its
/// size; the estimate made from its loose turn bounds said 14.5 million,
/// so healing's shell facing (a budget of 4 million) refused it (#371).
/// The estimate is capped by the pieces small enough to pass whatever
/// the bounds say.
#[test]
fn a_ruled_chamfer_is_estimated_as_it_meshes() {
    let b = ryukei_testkit::race::blend_body(267).expect("seed 267 blends");
    let params = MeshParams {
        max_triangles: 4_000_000,
        ..MeshParams::new(0.14, core::f64::consts::FRAC_PI_2)
    };
    let m = tessellate(&b, &params).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    assert!(m.triangles.len() < 10_000, "{}", m.triangles.len());
}

/// Issue #2459: the same chamfer at finer chords, whose rails bend hard
/// over a hundred thousandth of their length. The first estimate said 180
/// million triangles at 0.14 mm and the mesh was refused; it has 400
/// thousand. So its mass was refused too.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn a_ruled_chamfer_meshes_finely_and_is_weighed() {
    let b = ryukei_testkit::race::blend_body(267).expect("seed 267 blends");
    let m = tessellate(&b, &MeshParams::new(1.4e-4, 0.15)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    assert!(m.triangles.len() < 1_000_000, "{}", m.triangles.len());
    // A mesh that really is past the most allowed is still refused, by a
    // count near the mesh's.
    let few = MeshParams {
        max_triangles: 10_000,
        ..MeshParams::new(1.4e-4, 0.15)
    };
    match tessellate(&b, &few) {
        Err(Error::MeshTooLarge { triangles }) => {
            assert!((100_000..1_000_000).contains(&triangles), "{triangles}");
        }
        r => panic!("{:?}", r.map(|m| m.triangles.len())),
    }
    let case =
        ryukei_testkit::blend_bytes::blend_case(&ryukei_testkit::race::seed_bytes(267)).unwrap();
    let opts = ryukei::measure::MassOptions::default();
    let whole = ryukei::measure::mass(&case.body, 1.0, &opts)
        .unwrap()
        .volume;
    let cut = ryukei::measure::mass(&b, 1.0, &opts).unwrap().volume;
    assert!(
        cut.value() + cut.bound() < whole.value() - whole.bound(),
        "{cut:?} of {whole:?}"
    );
}

/// Issue #552: race body 482 (blend seed 267's, written to STEP in
/// millimetres and healed as ryucad imports it, part `p482`) left its
/// ruled spline face out as `RefinementStalled` at a chord of 1 mm and 15
/// degrees. Its triangles there failed the turn test alone, by a turn
/// rate along `u` bounded at 8e6 rad per unit across triangles 27 µm wide
/// in `u` and 1.7 mm long in `v`, and the edge the normal turns most
/// along was the short one, below refinement's floor. They are split
/// along their longest edge instead, down to the waiver's size.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn race_body_482s_ruled_face_meshes_at_a_millimetre() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/race-482.body"),
    )
    .unwrap();
    let body = ryukei::codec::decode_body(&bytes).unwrap();
    let work = ryukei::work::Work::unlimited();
    let m = ryukei::mesh::tessellate_with(&body, &MeshParams::new(1e-3, 15f64.to_radians()), &work)
        .unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(&body, &m).unwrap();
    let n = m.welded_triangles().count();
    println!("{n} triangles, {} units", work.spent());
    assert!(n < 100_000, "{n} triangles");
    assert!(work.spent() < 1 << 18, "{} units", work.spent());
}

/// Issue #1253: a connector contact's face, read as a reference (no
/// pcurves, so the mesher puts each edge sample on a face by projection),
/// on a rational bicubic bend: a semicircle each way, both its `v`
/// boundaries semicircles in the plane x = -3 mm, 3 mm apart. Its `v = 1`
/// edge lay a few tenths of a nanometre off the surface, a rounding inside
/// that plane, and projecting its middle sample kept only the far side's
/// foot, 3 mm away: the face was `EdgeOffSurface` and the neighbour across
/// the edge, its refinement wrong-footed, `RefinementStalled`.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn a_reference_bend_whose_edge_lies_a_rounding_inside_its_boundary_meshes() {
    use ryukei::geom::{KnotVector, NurbsSurface, Point3, Rigid, Surface, Vector3};
    use ryukei::heal::{ReferenceOptions, reference, seamed};
    use ryukei::name::OpKey;
    let third = 1.0 / 3.0;
    let w4 = [1.0, third, third, 1.0];
    let rows: [(f64, f64, f64, f64); 4] = [
        (0.0, -1.0, 2.0, 1.8),
        (0.0, -1.0, 2.0, 2.1),
        (0.3, -1.3, 2.3, 2.1),
        (0.3, -1.3, 2.3, 1.8),
    ];
    let mut pts = Vec::new();
    let mut w = Vec::new();
    for (i, &(x1, y0, y1, z)) in rows.iter().enumerate() {
        for (j, (x, y)) in [(-3.0, y0), (x1, y0), (x1, y1), (-3.0, y1)]
            .into_iter()
            .enumerate()
        {
            pts.push(Point3::new(x * 1e-3, y * 1e-3, z * 1e-3));
            w.push(w4[i] * w4[j]);
        }
    }
    let k = || KnotVector::clamped(3, &[0.0, 1.0], &[4, 4]).unwrap();
    let surface = Surface::Nurbs(std::sync::Arc::new(
        NurbsSurface::new([k(), k()], pts, Some(w)).unwrap(),
    ));
    let (sheet, _) =
        ryukei::sheet::from_surface(OpKey(1), &surface, [[0.0, 1.0], [0.0, 1.0]]).unwrap();
    let mut shape = seamed(&sheet, 1e-7).unwrap();
    // As a file's reference leaves it: no pcurves.
    for f in &mut shape.faces {
        for l in &mut f.loops {
            if let ryukei::heal::Loop::Edges(us) = l {
                for u in us {
                    u.pcurve = None;
                }
            }
        }
    }
    // The `v = 1` edge: both its ends at y >= 2 mm in the plane x = -3 mm,
    // moved a rounding inside the plane and 0.5 nm across the surface.
    let e = (0..shape.edges.len())
        .find(|&e| {
            let c = &shape.curves[shape.edges[e].curve];
            let [t0, t1] = shape.edges[e].interval;
            [t0, 0.5 * (t0 + t1), t1].iter().all(|&t| {
                let p = c.point(t);
                (p.x + 3e-3).abs() < 1e-12 && p.y > 1.9e-3
            })
        })
        .expect("the v = 1 edge");
    let moved = shape.curves[shape.edges[e].curve]
        .transformed(&Rigid::translation(Vector3::new(5e-15, 4e-10, -3e-10)));
    shape.curves.push(moved);
    shape.edges[e].curve = shape.curves.len() - 1;
    let (body, _) = reference(
        OpKey(2),
        &shape,
        &ReferenceOptions {
            tolerance_cap: 1e-4,
        },
    )
    .unwrap();
    // ryucad's normal and fine qualities for a body of this size.
    for (chord, angle) in [(2.5e-6, 15f64), (6e-7, 8f64)] {
        let m = tessellate(&body, &MeshParams::new(chord, angle.to_radians())).unwrap();
        assert_eq!(m.faults, [], "chord {chord}");
        check_mesh(&body, &m).unwrap();
    }
}

/// Issue #1253: an M2 screw read as a reference has a cylinder face with
/// no pcurves. Its box came from the axial range of its pcurves alone, so
/// with none it was the surface's box, the whole ±500 m size box; ryucad
/// sized the screw's display mesh by its faces' boxes, at a chord of
/// 0.22 m, and two of its planar faces were `BadDomain` there. Without
/// pcurves the axial range now comes from the edges' boxes.
#[test]
fn a_reference_cylinder_without_pcurves_has_a_box_its_own_size() {
    use ryukei::geom::{Rigid, Surface};
    use ryukei::heal::{ReferenceOptions, reference, seamed};
    use ryukei::name::OpKey;
    let (cyl, _) = ryukei::primitive::cylinder(OpKey(1), 1e-3, 3.5e-3, &Rigid::IDENTITY).unwrap();
    let mut shape = seamed(&cyl, 1e-7).unwrap();
    // As a file writes them: every edge a B-spline, so no pcurve is exact.
    for k in 0..shape.edges.len() {
        let e = shape.edges[k];
        let (n, rp) = shape.curves[e.curve].to_nurbs(e.interval).unwrap();
        shape
            .curves
            .push(ryukei::geom::Curve::Nurbs(std::sync::Arc::new(n)));
        shape.edges[k].curve = shape.curves.len() - 1;
        shape.edges[k].interval = e.interval.map(|t| rp.to_nurbs(t));
    }
    for f in &mut shape.faces {
        for l in &mut f.loops {
            if let ryukei::heal::Loop::Edges(us) = l {
                for u in us {
                    u.pcurve = None;
                }
            }
        }
    }
    let (body, _) = reference(
        OpKey(2),
        &shape,
        &ReferenceOptions {
            tolerance_cap: 1e-4,
        },
    )
    .unwrap();
    let mut seen = 0;
    for f in body.faces() {
        let s = body.surface(body.face(f).unwrap().surface).unwrap();
        if !matches!(s, Surface::Cylinder(_)) {
            continue;
        }
        seen += 1;
        let b = ryukei::intersect::face_box(&body, f);
        let d = (b.max() - b.min()).length();
        // The cylinder's own diagonal is about 4.6 mm.
        assert!(d < 5e-3, "face {f:?}: box diagonal {d}");
    }
    assert!(seen > 0);
    let m = tessellate(&body, &MeshParams::new(5e-4 * 4.6e-3, 15f64.to_radians())).unwrap();
    assert_eq!(m.faults, []);
}

/// Issue #1253: a connector contact's flat face (a reference) between two
/// internally tangent circles, r 0.15 and 0.125 mm, its outer and inner
/// loops touching at a point that each reaches through a vertex of its
/// own, the two vertices coincident. The loops' tangent arcs leave the
/// point a rounding apart in the parameter plane, so their first segments
/// crossed, too short to part: `BadDomain` at ryucad's fine quality.
#[test]
fn a_flat_face_between_tangent_circles_through_two_coincident_vertices_meshes() {
    use ryukei::geom::{Circle, Curve, Frame, Plane, Point3, Surface, Vector3};
    use ryukei::heal::{Edge, Face, Loop, ReferenceOptions, Shape, Shell, Use, Vertex, reference};
    use ryukei::name::OpKey;
    use ryukei::topo::Sense;
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let circle = |cx: f64, r: f64| {
        Curve::Circle(Circle::new(Frame::new(Point3::new(cx, 0.0, 0.0), z, x).unwrap(), r).unwrap())
    };
    let tangent = Point3::new(0.15e-3, 0.0, 0.0);
    let vertex = |point| Vertex {
        point,
        tolerance: 0.0,
        seam: false,
    };
    let full = [0.0, 2.0 * core::f64::consts::PI];
    let shape = Shape {
        surfaces: vec![Surface::Plane(Plane::new(
            Frame::new(Point3::ORIGIN, z, x).unwrap(),
        ))],
        curves: vec![circle(0.0, 0.15e-3), circle(0.025e-3, 0.125e-3)],
        vertices: vec![vertex(tangent), vertex(tangent)],
        edges: vec![
            Edge {
                curve: 0,
                interval: full,
                start: 0,
                end: 0,
                tolerance: 0.0,
            },
            Edge {
                curve: 1,
                interval: full,
                start: 1,
                end: 1,
                tolerance: 0.0,
            },
        ],
        faces: vec![Face {
            surface: 0,
            sense: Sense::Forward,
            loops: vec![
                Loop::Edges(vec![Use {
                    edge: 0,
                    sense: Sense::Forward,
                    pcurve: None,
                }]),
                Loop::Edges(vec![Use {
                    edge: 1,
                    sense: Sense::Reversed,
                    pcurve: None,
                }]),
            ],
            tolerance: 0.0,
        }],
        shells: vec![Shell {
            faces: vec![0],
            closed: false,
        }],
        sheets: vec![0],
        ..Shape::default()
    };
    let (body, _) = reference(
        OpKey(3),
        &shape,
        &ReferenceOptions {
            tolerance_cap: 1e-4,
        },
    )
    .unwrap();
    eprintln!("counts {:?}", body.counts());
    // ryucad's normal and fine qualities for a body 0.3 mm across (fine
    // at the chord's floor), and the chords between.
    for (chord, angle) in [(1.5e-7f64, 15f64), (1e-7, 8.0), (5e-7, 8.0), (2e-6, 8.0)] {
        let m = tessellate(&body, &MeshParams::new(chord, angle.to_radians())).unwrap();
        assert_eq!(m.faults, [], "chord {chord} angle {angle}");
        check_mesh(&body, &m).unwrap();
    }
}

/// #1695: meshing doesn't depend on a body's size. A torus of major
/// radius 54 times its minor one, meshed at a chord in proportion, gave
/// 58,390 triangles at a 1 mm minor radius and 380,574 at 10 µm: the
/// stretched plane's sample normals came from normalizing `S_u × S_v`,
/// an area per parameter squared under resolution on a face that small,
/// so the plane wasn't stretched. At any size from a millimetre to 7.8 µm
/// it is within 1 % (not bit for bit: the chord keeps back
/// `LINEAR_RESOLUTION` at every size).
#[test]
fn a_torus_meshes_alike_at_any_size() {
    use ryukei::geom::Rigid;
    use ryukei::name::OpKey;
    let count = |minor: f64| {
        let (b, _) =
            ryukei::primitive::torus(OpKey(1), 54.0 * minor, minor, &Rigid::IDENTITY).unwrap();
        let m = tessellate(&b, &MeshParams::new(0.019447 * minor, 8f64.to_radians())).unwrap();
        assert!(m.faults.is_empty(), "{minor}: {:?}", m.faults);
        m.triangles.len()
    };
    let at_one = count(1e-3);
    for minor in [1e-4, 1.5625e-5, 1.3465e-5, 1.25e-5, 1e-5, 7.8125e-6] {
        let n = count(minor) as f64;
        assert!(
            (n / at_one as f64 - 1.0).abs() <= 0.01,
            "minor {minor}: {n} against {at_one}"
        );
    }
}

/// Design 1512's scale sweep (#1695): every primitive, at a chord in
/// proportion to its size, meshes to the same triangle count at every
/// power of two from 2^-6 to 2^4, and within 2 % down to 2^-12. Below
/// that the chord nears `LINEAR_RESOLUTION`, which it keeps back at
/// every size. Factors that aren't powers of two move cones' and
/// frustums' counts by up to 43 % (100 times a frustum: 3,022 against
/// 2,112), on main as after ryukei 31.A: #1811, not swept here.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, a minute in debug")]
fn every_primitive_meshes_alike_at_powers_of_two() {
    use ryukei::geom::Rigid;
    use ryukei::name::OpKey;
    use ryukei::primitive;
    let at = Rigid::IDENTITY;
    let make = |k: usize, s: f64| {
        match k {
            0 => primitive::block(OpKey(1), 2.0 * s, s, 0.5 * s, &at),
            1 => primitive::cylinder(OpKey(1), 0.5 * s, s, &at),
            2 => primitive::cone(OpKey(1), 0.5 * s, s, &at),
            3 => primitive::frustum(OpKey(1), 0.5 * s, 0.25 * s, s, &at),
            4 => primitive::sphere(OpKey(1), 0.5 * s, &at),
            _ => primitive::torus(OpKey(1), s, 0.25 * s, &at),
        }
        .unwrap()
        .0
    };
    for k in 0..6 {
        let count = |j: i32| {
            let s = ryukei::math::pow(2.0, j as f64);
            let m = tessellate(&make(k, s), &MeshParams::new(2e-3 * s, 0.3)).unwrap();
            assert!(
                m.faults.is_empty(),
                "primitive {k} at 2^{j}: {:?}",
                m.faults
            );
            m.triangles.len()
        };
        let one = count(0);
        for j in -6..=4 {
            assert_eq!(count(j), one, "primitive {k} at 2^{j}");
        }
        for j in -12..-6 {
            let n = count(j);
            assert!(
                (n as f64 / one as f64 - 1.0).abs() <= 0.02,
                "primitive {k} at 2^{j}: {n} against {one}"
            );
        }
    }
}

/// ryukei 36.F (#1811, Q2490): at scale factors that aren't powers of two
/// a cone's and a frustum's conical face meshes to another count, within
/// the rounding `uv::scale` makes on purpose. It rounds each direction's
/// speed to a power of two, so the stretched plane stays the same plane,
/// bit for bit, at any power-of-two size; a cone's angle and length
/// directions scale apart, so between powers of two the plane's aspect
/// moves by up to √2 each way, and the refinement with it. The conical
/// face stays within a factor of 2 of its count at 1, with no faults, and
/// the caps and edges, whose planes and samples don't round, are equal.
/// Blocks, cylinders, spheres and tori mesh alike at 100 and at 1/100.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in release, a minute in debug")]
fn cones_mesh_within_the_planes_rounding_at_any_scale() {
    use ryukei::geom::{Rigid, Surface};
    use ryukei::name::OpKey;
    use ryukei::primitive;
    let at = Rigid::IDENTITY;
    let make = |k: usize, s: f64| {
        match k {
            0 => primitive::block(OpKey(1), 2.0 * s, s, 0.5 * s, &at),
            1 => primitive::cylinder(OpKey(1), 0.5 * s, s, &at),
            2 => primitive::cone(OpKey(1), 0.5 * s, s, &at),
            3 => primitive::frustum(OpKey(1), 0.5 * s, 0.25 * s, s, &at),
            4 => primitive::sphere(OpKey(1), 0.5 * s, &at),
            _ => primitive::torus(OpKey(1), s, 0.25 * s, &at),
        }
        .unwrap()
        .0
    };
    // Each face's triangles, whether it is planar, and each edge's points.
    let counts = |k: usize, s: f64| {
        let b = make(k, s);
        let m = tessellate(&b, &MeshParams::new(2e-3 * s, 0.3)).unwrap();
        assert!(m.faults.is_empty(), "primitive {k} at {s}: {:?}", m.faults);
        let faces: Vec<(usize, bool)> = m
            .faces
            .iter()
            .map(|f| {
                let surface = b.surface(b.face(f.face).unwrap().surface).unwrap();
                (f.triangles.len(), matches!(surface, Surface::Plane(_)))
            })
            .collect();
        let edges: Vec<usize> = m.edges.iter().map(|e| e.positions.len()).collect();
        (faces, edges)
    };
    for k in [0, 1, 4, 5] {
        let one = counts(k, 1.0);
        for s in [100.0, 0.01] {
            assert_eq!(counts(k, s), one, "primitive {k} at {s}");
        }
    }
    for k in [2, 3] {
        let (faces, edges) = counts(k, 1.0);
        for s in [100.0, 0.01, 1.5, 3.0] {
            let (at_s, edges_at_s) = counts(k, s);
            assert_eq!(edges_at_s, edges, "primitive {k} at {s}: edges");
            for (&(n, planar), &(n_s, _)) in faces.iter().zip(&at_s) {
                if planar {
                    assert_eq!(n_s, n, "primitive {k} at {s}: a cap");
                } else {
                    let r = n_s as f64 / n as f64;
                    assert!(
                        (0.5..=2.0).contains(&r),
                        "primitive {k} at {s}: {n_s} against {n}"
                    );
                }
            }
        }
    }
}

/// Issue #1843: curved walls about as tall as the chord (a 10 µm raised
/// logo on a 38 mm label) kept asking for samples on their long edges, and
/// the mesher halved every segment of those edges each round: 50 samples
/// became 3,841 to 10,241, and the plate's big planes took them all. The
/// first three made 46,722, 145,074 and 70,702 triangles.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn walls_as_tall_as_the_chord_mesh_in_thousands() {
    // The units are twice what each spends.
    for (sides, height, units) in [
        (100, 1e-5, 67_000),
        (20, 1e-5, 103_000),
        (100, 6e-6, 41_000),
        (10, 1e-5, 51_000),
    ] {
        let body = ryukei_testkit::thin_walls::thin_walls(sides, height);
        let work = ryukei::work::Work::unlimited();
        let params = MeshParams::new(5e-6, 8f64.to_radians());
        let m = ryukei::mesh::tessellate_with(&body, &params, &work).unwrap();
        assert!(m.faults.is_empty(), "{sides} {height}: {:?}", m.faults);
        check_mesh(&body, &m).unwrap();
        let n = m.welded_triangles().count();
        println!(
            "{sides} sides {height} m: {n} triangles, {} units",
            work.spent()
        );
        assert!(n <= 6_000, "{sides} sides, {height} m: {n} triangles");
        let spent = work.spent();
        assert!(spent <= units, "{sides} sides, {height} m: {spent} units");
    }
}

/// Some faces meshed alone: those and no others, each on the surface it
/// is of, within the chord.
#[test]
fn some_faces_are_meshed_alone() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/refolded-bent-wall.body"),
    )
    .unwrap();
    let body = ryukei::codec::decode_body(&bytes).unwrap();
    let params = MeshParams::new(1e-4, 0.3);
    let work = ryukei::work::Work::unlimited();
    let all: Vec<_> = body.faces().collect();
    for faces in [&all[..1], &all[1..3], &all[..]] {
        let m = tessellate_faces_with(&body, faces, &params, &work).unwrap();
        assert!(m.faults.is_empty(), "{:?}", m.faults);
        let got: Vec<_> = m.faces.iter().map(|f| f.face).collect();
        assert_eq!(got, faces);
        for f in &m.faces {
            assert!(!f.triangles.is_empty());
            let surface = body.surface(body.face(f.face).unwrap().surface).unwrap();
            for c in &m.corners[f.corners.start as usize..f.corners.end as usize] {
                let off = surface.project(m.positions[c.position as usize]).distance;
                assert!(off <= 1e-4, "{off}");
            }
        }
    }
    let none = tessellate_faces_with(&body, &[], &params, &work).unwrap();
    assert!(none.faces.is_empty() && none.triangles.is_empty());
}

/// #2405: two faces sharing an edge that ends beside the tip of one of
/// them (a spline patch with a side collapsed to a point), within the
/// edge's tolerance of the tip but not on it. The edge's vertex projects
/// to one side of the patch's parameter plane and the edge's curve beside
/// it to the other, a jump no bisection closes: the edge ran to its depth
/// limit and both faces were `RefinementStalled` at every quality.
/// `second` puts another vertex on the tip itself, a short edge running
/// from it to the first.
fn beside_a_tip(second: bool, turned: f64, lean: f64) -> ryukei::topo::Body {
    use ryukei::geom::{Curve, Frame, KnotVector, Line, NurbsSurface, Plane, Point3, Surface};
    use ryukei::heal::{Edge, Face, Loop, ReferenceOptions, Shape, Shell, Use, Vertex, reference};
    use ryukei::name::OpKey;
    use ryukei::topo::Sense;
    let (l, bow) = (1e-2, 2e-3);
    let at = |a: f64, r: f64, z: f64| {
        let a = a + turned;
        Point3::new(r * ryukei::math::cos(a), r * ryukei::math::sin(a), z)
    };
    let (tip, open) = (Point3::ORIGIN, 1.2);
    // The tip's patch: v = 0 is the tip, v = 1 a bowed row across the
    // sector's opening.
    let k = |d: usize| KnotVector::clamped(d, &[0.0, 1.0], &[d + 1, d + 1]).unwrap();
    let mut points = Vec::new();
    for (a, z) in [(0.0, 0.0), (0.5 * open, bow), (open, 0.0)] {
        points.extend([tip, at(a, l, z)]);
    }
    let patch = NurbsSurface::new([k(2), k(1)], points, None).unwrap();
    // Its neighbour over the edge at `open`: flat.
    let far = [at(open + 0.8, l, 0.0), at(open + 0.8, 0.2 * l, 0.0)];
    // The first vertex, past the tip and nearest the patch's far side
    // (u = 0), and where the shared edge's curve ends, on its own (u = 1).
    let vertex = at(lean, 2.5e-6, 0.0);
    let corners = [at(0.0, l, 0.0), at(open, l, 0.0)];
    let end = at(open, 1.8e-6, 0.0);
    let line = |p: Point3, q: Point3| {
        let d = q - p;
        // A spline, as files write every edge.
        let c = Curve::Line(Line::new(p, d / d.length()).unwrap());
        let (n, r) = c.to_nurbs([0.0, d.length()]).unwrap();
        let ends = [0.0, d.length()].map(|t| r.to_nurbs(t));
        (Curve::Nurbs(std::sync::Arc::new(n)), ends)
    };
    let mut vertices = vec![vertex, corners[0], corners[1], far[0], far[1]];
    // Curve, start and end: the shared edge is edge 0, 3 µm loose.
    let row = {
        let c = ryukei::geom::NurbsCurve::new(
            k(2),
            vec![corners[0], at(0.5 * open, l, bow), corners[1]],
            None,
        )
        .unwrap();
        (Curve::Nurbs(std::sync::Arc::new(c)), [0.0, 1.0])
    };
    // Its parameter runs unevenly, so no pcurve on the patch is exact.
    let shared = {
        let points = vec![end, end + (corners[1] - end) * 0.3, corners[1]];
        let c = ryukei::geom::NurbsCurve::new(k(2), points, None).unwrap();
        (Curve::Nurbs(std::sync::Arc::new(c)), [0.0, 1.0])
    };
    let mut edges = vec![
        (shared, 0, 2),
        (row, 1, 2),
        (line(corners[1], far[0]), 2, 3),
        (line(far[0], far[1]), 3, 4),
        (line(far[1], vertex), 4, 0),
    ];
    // The patch's loop: out along u = 0, along the row, back to the tip.
    let mut uses = vec![(1, Sense::Forward), (0, Sense::Reversed)];
    if second {
        vertices.push(tip);
        edges.push((line(vertex, tip), 0, 5));
        edges.push((line(tip, corners[0]), 5, 1));
        uses.extend([(5, Sense::Forward), (6, Sense::Forward)]);
    } else {
        edges.push((line(vertex, corners[0]), 0, 1));
        uses.push((5, Sense::Forward));
    }
    let used = |uses: Vec<(usize, Sense)>| {
        vec![Loop::Edges(
            uses.into_iter()
                .map(|(edge, sense)| Use {
                    edge,
                    sense,
                    pcurve: None,
                })
                .collect(),
        )]
    };
    let mut shape = Shape {
        surfaces: vec![
            Surface::Nurbs(std::sync::Arc::new(patch)),
            Surface::Plane(Plane::new(Frame::WORLD)),
        ],
        vertices: vertices
            .iter()
            .map(|&point| Vertex {
                point,
                tolerance: 0.0,
                seam: false,
            })
            .collect(),
        shells: vec![Shell {
            faces: vec![0, 1],
            closed: false,
        }],
        sheets: vec![0],
        ..Shape::default()
    };
    for (i, ((curve, interval), start, end)) in edges.into_iter().enumerate() {
        shape.curves.push(curve);
        shape.edges.push(Edge {
            curve: i,
            interval,
            start,
            end,
            tolerance: if i == 0 { 3e-6 } else { 0.0 },
        });
    }
    let faces = [
        used(uses),
        used([0, 2, 3, 4].map(|e| (e, Sense::Forward)).to_vec()),
    ];
    for (surface, loops) in faces.into_iter().enumerate() {
        shape.faces.push(Face {
            surface,
            sense: Sense::Forward,
            loops,
            tolerance: 0.0,
        });
    }
    let (body, report) = reference(
        OpKey(4),
        &shape,
        &ReferenceOptions {
            tolerance_cap: 1e-4,
        },
    )
    .unwrap();
    assert_eq!(report.dropped_faces, []);
    body
}

/// [`beside_a_tip`]'s body at `chord` (its triangles' turn `angle`
/// degrees): every face meshed, watertight, and each triangle's middle
/// within the chord and the shared edge's tolerance of its face.
fn meshes_beside_a_tip(second: bool, turned: f64, lean: f64, chord: f64, angle: f64) {
    let at = format!("second {second} turned {turned} lean {lean} chord {chord}");
    let body = beside_a_tip(second, turned, lean);
    let m = tessellate(&body, &MeshParams::new(chord, angle.to_radians())).unwrap();
    assert_eq!(m.faults, [], "{at}");
    assert_eq!(m.faces.len(), 2, "{at}");
    check_mesh(&body, &m).unwrap_or_else(|e| panic!("{at}: {e:?}"));
    let loosest = body
        .edges()
        .map(|e| body.edge(e).unwrap().tolerance.get())
        .fold(0.0, f64::max);
    assert!(loosest < 1e-5, "{at}: {loosest}");
    for f in &m.faces {
        let s = body.surface(body.face(f.face).unwrap().surface).unwrap();
        for t in &m.triangles[f.triangles.start as usize..f.triangles.end as usize] {
            let c = t.map(|c| m.corners[c as usize]);
            let p = c.map(|c| m.positions[c.position as usize]);
            let mid = p[0] + ((p[1] - p[0]) + (p[2] - p[0])) / 3.0;
            // A point of the face near enough says so without a
            // projection, which is slow over a fine mesh's triangles.
            let of = |x: fn(&ryukei::mesh::Corner) -> f64| c.iter().map(x).sum::<f64>() / 3.0;
            let near = s.point(of(|c| c.uv.x), of(|c| c.uv.y));
            if near.distance(mid) > chord + loosest {
                let d = s.distance(mid);
                assert!(d <= chord + loosest, "{at}: {d}");
            }
        }
    }
}

#[test]
fn an_edge_ending_beside_a_tip_within_its_tolerance_meshes() {
    for second in [false, true] {
        meshes_beside_a_tip(second, 0.7, -1.2, 1.5e-4, 45.0);
    }
}

/// [`an_edge_ending_beside_a_tip_within_its_tolerance_meshes`] at
/// ryucad's coarse, normal and fine qualities for a body this size, the
/// body turned and the vertex round the tip. At fine the chord is under
/// the gap between the vertex and the edge's curve.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn an_edge_ending_beside_a_tip_meshes_at_every_quality() {
    let poses = [(0.0, -1.2), (0.7, -1.2), (0.0, -0.6), (2.9, -1.4)];
    std::thread::scope(|s| {
        for (turned, lean) in poses {
            s.spawn(move || {
                for second in [false, true] {
                    for (chord, angle) in [(1.5e-4, 45f64), (7e-6, 15.0), (1.8e-6, 8.0)] {
                        meshes_beside_a_tip(second, turned, lean, chord, angle);
                    }
                }
            });
        }
    });
}
