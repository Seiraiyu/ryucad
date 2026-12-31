use super::*;
use crate::geom::pipe::tests::on_plane;
use crate::geom::{Rigid, Vector2};
use crate::name::Derive;
use crate::name::{OpKey, Role};
use crate::primitive;
use crate::topo::fixture::{hollow_cube, tetrahedron};
use crate::topo::{CurveId, EntityId};

fn round_trip(b: &Body) -> Body {
    let bytes = encode_body(b);
    assert!(bytes.starts_with(BODY_MAGIC));
    let d = decode_body(&bytes).unwrap();
    assert_eq!(d.dump(), b.dump());
    assert_eq!(encode_body(&d), bytes, "a decoded body encodes alike");
    d
}

/// A tetrahedron carrying every kind of curve, surface and pcurve, some
/// NURBS shared by several entries and by a swept surface, and a sweep
/// shared by two.
fn every_kind() -> Body {
    let mut b = tetrahedron();
    let f = Frame::new(
        Point3::new(0.1, 0.2, 0.3),
        Vector3::new(0.2, 0.3, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    b.add_curve(Curve::Circle(Circle::new(f, 2.0).unwrap()));
    b.add_curve(Curve::Ellipse(Ellipse::new(f, 3.0, 2.0).unwrap()));
    let (n, _) = Circle::new(f, 1.5).unwrap().to_nurbs().unwrap();
    let shared = Arc::new(n);
    b.add_curve(Curve::Nurbs(shared.clone()));
    b.add_curve(Curve::Nurbs(shared.clone()));
    b.add_surface(Surface::Cylinder(Cylinder::new(f, 1.0).unwrap()));
    b.add_surface(Surface::Cone(Cone::new(f, 1.0, 0.4).unwrap()));
    b.add_surface(Surface::Sphere(Sphere::new(f, 1.0).unwrap()));
    b.add_surface(Surface::Torus(Torus::new(f, 2.0, 0.5).unwrap()));
    let (s, _) = Surface::Plane(Plane::new(f))
        .to_nurbs([[0.0, 1.0], [0.0, 2.0]])
        .unwrap();
    b.add_surface(Surface::Nurbs(Arc::new(s)));
    let e = Extrusion::new(Curve::Nurbs(shared), Vector3::new(0.3, 0.1, 1.0)).unwrap();
    let e = Arc::new(e);
    b.add_surface(Surface::Extrusion(e.clone()));
    b.add_surface(Surface::Extrusion(e));
    let tube = Frame::new(
        Point3::new(3.0, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let tube = Curve::Circle(Circle::new(tube, 1.0).unwrap());
    let r = Revolution::new(Frame::WORLD, tube).unwrap();
    b.add_surface(Surface::Revolution(Arc::new(r)));
    b.add_surface(Surface::Pipe(Arc::new(on_plane())));
    b.add_surface(Surface::Pipe(Arc::new(
        crate::geom::pipe::tests::on_spline_plane(),
    )));
    b.add_surface(Surface::Pipe(Arc::new(
        crate::geom::pipe::tests::round_extrusion(),
    )));
    let sweep = Arc::new(crate::geom::path_sweep::tests::straight());
    b.add_surface(Surface::Sweep(sweep.clone()));
    b.add_surface(Surface::Sweep(sweep));
    b.add_surface(Surface::Sweep(Arc::new(
        crate::geom::path_sweep::tests::level(),
    )));
    // An offset shared twice, and one of an offset (which flattens).
    let offset = Arc::new(
        crate::geom::Offset::new(
            crate::geom::offset::tests::wavy(),
            0.1,
            [[0.0, 1.0], [0.2, 0.9]],
        )
        .unwrap(),
    );
    b.add_surface(Surface::Offset(offset.clone()));
    b.add_surface(Surface::Offset(offset.clone()));
    b.add_surface(
        Surface::Offset(offset)
            .offset_within(-0.05, [[0.0, 0.5], [0.0, 1.0]])
            .unwrap()
            .unwrap(),
    );
    // A bent surface shared twice, and an offset of one.
    let bent = Arc::new(crate::geom::bent::tests::bent_hole());
    b.add_surface(Surface::Bent(bent.clone()));
    b.add_surface(Surface::Bent(bent.clone()));
    let domain = bent.domain();
    b.add_surface(
        Surface::Bent(bent)
            .offset_within(1e-4, domain)
            .unwrap()
            .unwrap(),
    );
    let f2 = Frame2::new(Point2::new(1.0, 2.0), Vector2::new(1.0, 0.3), false).unwrap();
    b.add_curve2(Curve2::Line2(
        Line2::new(Point2::new(0.0, 0.5), Vector2::new(0.3, 1.0)).unwrap(),
    ));
    b.add_curve2(Curve2::Circle2(Circle2::new(f2, 3.0).unwrap()));
    b.add_curve2(Curve2::Ellipse2(Ellipse2::new(f2, 3.0, 2.0).unwrap()));
    let knots = KnotVector::periodic(2, &[0.0, 1.0, 2.0, 3.0], &[1, 1, 1, 1]).unwrap();
    let pts = vec![
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 1.0),
        Point2::new(2.0, 0.0),
    ];
    let n2 = NurbsCurve2::new(knots, pts, Some(vec![1.0, 0.5, 2.0])).unwrap();
    let n2 = Arc::new(n2);
    b.add_curve2(Curve2::Nurbs2(n2.clone()));
    b.add_curve2(Curve2::Nurbs2(n2));
    b
}

#[test]
fn every_kind_of_geometry_round_trips_bit_for_bit() {
    round_trip(&every_kind());
}

/// Offsets past their focal surfaces (design 484), turned and inverted,
/// shared and alone: tag 13, rebuilt with their way.
#[test]
fn offsets_past_their_focal_surface_round_trip() {
    use crate::geom::offset::tests::{ball, tube};
    let mut b = tetrahedron();
    let turned = Arc::new(
        crate::geom::Offset::inverted_new(tube(), -0.75, [[0.0, 1.0], [-0.5, 0.5]]).unwrap(),
    );
    assert!(turned.turned());
    b.add_surface(Surface::Offset(turned.clone()));
    b.add_surface(Surface::Offset(turned));
    let (n, band) = ball();
    let inverted = crate::geom::Offset::inverted_new(n, -2.0, band).unwrap();
    assert!(inverted.passes_focal() && !inverted.turned());
    b.add_surface(Surface::Offset(Arc::new(inverted)));
    // The dump writes each offset's way, so decoding kept it.
    let dump = round_trip(&b).dump();
    assert_eq!(dump.matches(" turned ").count(), 2);
    assert_eq!(dump.matches(" inverted ").count(), 1);
}

/// Offsets whose box crosses a fold (ryukei 31.D), either way: tag 15,
/// rebuilt up to their folds with their way.
#[test]
fn offsets_up_to_their_folds_round_trip() {
    use crate::geom::offset::{Turn, Watch};
    let tube = crate::geom::offset::fold::tests::elliptic_tube();
    let cell = [[0.0, core::f64::consts::TAU], [0.0, 1.0]];
    let mut b = tetrahedron();
    for way in [Turn::Regular, Turn::Turned] {
        let o = crate::geom::Offset::part_new(tube.clone(), -0.45, cell, way, Watch::of_a_test())
            .unwrap();
        assert!(o.has_folds());
        b.add_surface(Surface::Offset(Arc::new(o)));
    }
    // The dump writes each offset's way and folds, so decoding kept them.
    let dump = round_trip(&b).dump();
    assert_eq!(dump.matches(" folds ").count(), 2);
    assert_eq!(dump.matches(" turned folds ").count(), 1);
}

#[test]
fn shared_geometry_stays_shared() {
    let b = every_kind();
    let d = round_trip(&b);
    let nurbs = |b: &Body| -> Vec<Arc<NurbsCurve>> {
        b.curves
            .live()
            .filter_map(|(_, c)| match c {
                Curve::Nurbs(n) => Some(n.clone()),
                _ => None,
            })
            .collect()
    };
    let n = nurbs(&d);
    assert_eq!(n.len(), 2);
    assert!(Arc::ptr_eq(&n[0], &n[1]));
    let swept: Vec<_> = d
        .surfaces
        .live()
        .filter_map(|(_, s)| match s {
            Surface::Extrusion(e) => Some(e.clone()),
            _ => None,
        })
        .collect();
    assert!(Arc::ptr_eq(&swept[0], &swept[1]));
    let Curve::Nurbs(inner) = swept[0].curve() else {
        panic!("a NURBS generator")
    };
    assert!(Arc::ptr_eq(inner, &n[0]), "shared across a swept surface");
    let n2: Vec<_> = d
        .curves2
        .live()
        .filter_map(|(_, c)| match c {
            Curve2::Nurbs2(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    assert!(Arc::ptr_eq(&n2[0], &n2[1]));
}

#[test]
fn tombstones_ids_and_compaction_survive() {
    let mut b = every_kind();
    b.curves.kill(CurveId::from_index(7));
    let mut d = round_trip(&b);
    assert_eq!(d.curves.slot_count(), b.curves.slot_count());
    assert_eq!(d.curve(CurveId::from_index(7)), None);
    let (rb, rd) = (b.compact(), d.compact());
    assert_eq!(rb, rd);
    assert_eq!(b.dump(), d.dump());
}

#[test]
fn names_recipes_and_their_absence_survive() {
    let b = tetrahedron();
    let d = round_trip(&b);
    for f in b.faces() {
        let n = b.name_of(EntityId::Face(f)).unwrap();
        assert_eq!(d.by_name(n), Some(EntityId::Face(f)));
        assert_eq!(d.recipe(n), b.recipe(n));
    }
    let mut quiet = tetrahedron();
    quiet.set_recipes(false);
    let d = round_trip(&quiet);
    assert!(d.recipes.is_none());
}

#[test]
fn primitives_and_cavities_round_trip_and_check() {
    let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let k = OpKey(1);
    let bodies = [
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
        primitive::sphere(k, 1.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
        hollow_cube(),
        Body::new(),
    ];
    for b in &bodies {
        let d = round_trip(b);
        assert_eq!(crate::check::check(&d), crate::check::check(b));
    }
}

#[test]
fn bytes_cut_short_or_added_to_are_refused() {
    let bytes = encode_body(&every_kind());
    for n in 0..bytes.len() {
        assert!(
            matches!(decode_body(&bytes[..n]), Err(Error::InvalidEncoding { .. })),
            "{n}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(
        decode_body(&longer).unwrap_err(),
        Error::InvalidEncoding {
            what: "bytes after the end"
        }
    );
    let mut other = bytes;
    other[12] = b'2';
    assert_eq!(
        decode_body(&other).unwrap_err(),
        Error::InvalidEncoding {
            what: "not this format or version"
        }
    );
}

#[test]
fn corrupted_bytes_are_refused_or_decode_never_panicking() {
    let bytes = encode_body(&tetrahedron());
    for i in BODY_MAGIC.len()..bytes.len() {
        for flip in [0x01u8, 0x80, 0xff] {
            let mut b = bytes.clone();
            b[i] ^= flip;
            if let Ok(d) = decode_body(&b) {
                // Whatever decodes is structurally sound.
                assert_eq!(check_topology(&d), []);
            }
        }
    }
}

#[test]
fn a_broken_ring_is_refused() {
    let mut b = tetrahedron();
    let f = b.faces().next().unwrap();
    let other = b.faces().nth(2).unwrap();
    b.faces[f].next = other;
    assert_eq!(
        decode_body(&encode_body(&b)).unwrap_err(),
        Error::InvalidEncoding {
            what: "a body the structural checks refuse"
        }
    );
}

#[test]
fn journals_round_trip_every_event() {
    let n = |k| Name::derive(OpKey(k), Role::NewFace, &[]);
    let mut j = Journal::new();
    j.push(Event::Created(n(1)));
    j.push(Event::Deleted(n(2)));
    j.push(Event::Modified(n(3)));
    j.push(Event::Split {
        parent: n(4),
        children: vec![n(5), n(6)],
    });
    j.push(Event::merged(n(7), n(8), n(9)));
    j.push(Event::Placed {
        tool: ToolKey(u128::MAX - 3),
        from: n(10),
        to: n(11),
    });
    j.push(Event::Replaced {
        old: n(12),
        new: vec![],
    });
    let bytes = encode_journal(&j);
    assert!(bytes.starts_with(JOURNAL_MAGIC));
    assert_eq!(decode_journal(&bytes).unwrap(), j);
    assert_eq!(
        decode_journal(&encode_journal(&Journal::new())).unwrap(),
        Journal::new()
    );
    for k in 0..bytes.len() {
        assert!(decode_journal(&bytes[..k]).is_err(), "{k}");
    }
    assert!(decode_journal(&encode_body(&tetrahedron())).is_err());
    assert!(decode_body(&bytes).is_err());
}

#[test]
fn meshes_round_trip_and_bad_ones_are_refused() {
    use crate::mesh::{MeshParams, tessellate};
    let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    for b in [
        primitive::torus(OpKey(1), 2.0, 0.5, &t).unwrap().0,
        primitive::cone(OpKey(1), 1.0, 2.0, &t).unwrap().0,
        Body::new(),
    ] {
        let m = tessellate(&b, &MeshParams::new(2e-2, 0.5)).unwrap();
        let bytes = encode_mesh(&m);
        assert!(bytes.starts_with(MESH_MAGIC));
        assert_eq!(decode_mesh(&bytes).unwrap(), m);
        assert_eq!(encode_mesh(&decode_mesh(&bytes).unwrap()), bytes);
        for n in (0..bytes.len()).step_by(5) {
            assert!(decode_mesh(&bytes[..n]).is_err(), "{n}");
        }
    }
    let mut m = tessellate(&tetrahedron(), &MeshParams::new(2e-2, 0.5)).unwrap();
    m.faults.push(FaceFault {
        face: crate::topo::FaceId::from_index(1),
        kind: MeshFaultKind::BoundaryNotResolved {
            edge: crate::topo::EdgeId::from_index(2),
        },
    });
    assert_eq!(decode_mesh(&encode_mesh(&m)).unwrap(), m);
    // Faces drawn as strips: a list after the faults, only when there are
    // some, so the mesh without them keeps its bytes.
    let plain = encode_mesh(&m);
    m.faces[1].strip = true;
    m.faces[3].strip = true;
    let bytes = encode_mesh(&m);
    assert_eq!(bytes[..plain.len()], plain[..]);
    assert_eq!(bytes.len(), plain.len() + 12);
    assert_eq!(decode_mesh(&bytes).unwrap(), m);
    for n in plain.len() + 1..bytes.len() {
        assert!(decode_mesh(&bytes[..n]).is_err(), "{n}");
    }
    let mut out_of_order = plain.clone();
    for x in [2u32, 3, 1] {
        out_of_order.extend_from_slice(&x.to_le_bytes());
    }
    assert!(decode_mesh(&out_of_order).is_err());
    let mut past = plain.clone();
    for x in [1u32, m.faces.len() as u32] {
        past.extend_from_slice(&x.to_le_bytes());
    }
    assert!(decode_mesh(&past).is_err());
    let mut empty = plain;
    empty.extend_from_slice(&0u32.to_le_bytes());
    assert!(decode_mesh(&empty).is_err());
    m.faces[1].strip = false;
    m.faces[3].strip = false;
    m.triangles.push([0, 0, m.corners.len() as u32]);
    assert_eq!(
        decode_mesh(&encode_mesh(&m)).unwrap_err(),
        Error::InvalidEncoding {
            what: "a triangle past the corners"
        }
    );
    assert!(decode_mesh(&encode_body(&tetrahedron())).is_err());
}

#[test]
fn rigid_motions_round_trip_and_others_are_refused() {
    let a = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
    let b = Rigid::translation(Vector3::new(0.1, -0.2, 0.3)).then_after(&a);
    for r in [Rigid::IDENTITY, a, b, b.then_after(&b).then_after(&a)] {
        let bytes = encode_rigid(&r);
        let d = decode_rigid(&bytes).unwrap();
        assert_eq!(d, r);
        assert_eq!(encode_rigid(&d), bytes);
    }
    let mut bytes = encode_rigid(&a);
    assert!(decode_rigid(&bytes[..95]).is_err());
    bytes[0..8].copy_from_slice(&2.0f64.to_bits().to_le_bytes());
    assert!(decode_rigid(&bytes).is_err(), "not orthonormal");
    let mut flipped = encode_rigid(&Rigid::IDENTITY);
    flipped[64..72].copy_from_slice(&(-1.0f64).to_bits().to_le_bytes());
    assert!(decode_rigid(&flipped).is_err(), "a reflection");
    let mut nan = encode_rigid(&Rigid::IDENTITY);
    nan[88..96].copy_from_slice(&f64::NAN.to_bits().to_le_bytes());
    assert!(decode_rigid(&nan).is_err());
}

#[test]
fn flat_maps_round_trip_and_damage_is_refused() {
    use crate::sheet_metal::{Allowance, SheetOptions, UnfoldSpec, recognize, unfold};
    let b = crate::sheet_metal::tests::l_bracket();
    let m = recognize(&b, &SheetOptions::default()).unwrap();
    let u = unfold(OpKey(1), &b, &m, &UnfoldSpec::all(Allowance::KFactor(0.4))).unwrap();
    let bytes = encode_flat_map(&u.map);
    let d = decode_flat_map(&bytes).unwrap();
    assert_eq!(d, u.map);
    assert_eq!(encode_flat_map(&d), bytes);
    for cut in [0, 10, bytes.len() / 2, bytes.len() - 1] {
        assert!(decode_flat_map(&bytes[..cut]).is_err());
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode_flat_map(&longer).is_err());
    // A negative thickness.
    let mut bad = bytes.clone();
    let at = FLAT_MAP_MAGIC.len();
    bad[at..at + 8].copy_from_slice(&(-1.0f64).to_bits().to_le_bytes());
    assert!(decode_flat_map(&bad).is_err());
    assert!(decode_flat_map(&encode_body(&b)).is_err());
}

#[test]
fn flat_patterns_round_trip_and_damage_is_refused() {
    use crate::sheet_metal::{Allowance, SheetOptions, UnfoldSpec, recognize, unfold};
    let b = crate::sheet_metal::tests::l_bracket();
    let m = recognize(&b, &SheetOptions::default()).unwrap();
    let u = unfold(OpKey(1), &b, &m, &UnfoldSpec::all(Allowance::KFactor(0.4))).unwrap();
    let bytes = encode_flat_pattern(&u.pattern);
    let d = decode_flat_pattern(&bytes).unwrap();
    assert_eq!(d, u.pattern);
    assert_eq!(encode_flat_pattern(&d), bytes);
    for cut in [0, 10, bytes.len() / 2, bytes.len() - 1] {
        assert!(decode_flat_pattern(&bytes[..cut]).is_err());
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode_flat_pattern(&longer).is_err());
    // A negative thickness (right after the magic and the frame).
    let mut bad = bytes.clone();
    let at = FLAT_PATTERN_MAGIC.len() + 72;
    bad[at..at + 8].copy_from_slice(&(-1.0f64).to_bits().to_le_bytes());
    assert!(decode_flat_pattern(&bad).is_err());
    assert!(decode_flat_pattern(&encode_flat_map(&u.map)).is_err());
}

#[test]
fn projections_round_trip_and_damage_is_refused() {
    use crate::geom::Vector3;
    use crate::project::{Placed, View, ViewOptions, view};
    let (block, _) = primitive::block(OpKey(1), 0.02, 0.01, 0.005, &Rigid::IDENTITY).unwrap();
    let (ball, _) = primitive::sphere(OpKey(2), 0.004, &Rigid::IDENTITY).unwrap();
    let v = View::new(Vector3::new(1.0, -1.0, 1.0), Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let placed = [
        Placed {
            body: &block,
            place: Rigid::IDENTITY,
        },
        Placed {
            body: &ball,
            place: Rigid::IDENTITY,
        },
    ];
    let p = view(&placed, &v, &ViewOptions::default()).unwrap();
    assert!(p.pieces.len() > 10 && !p.silhouettes[1].branches.is_empty());
    let bytes = encode_projection(&p);
    let d = decode_projection(&bytes).unwrap();
    assert_eq!(d, p);
    assert_eq!(encode_projection(&d), bytes);
    for cut in [0, 10, bytes.len() / 2, bytes.len() - 1] {
        assert!(decode_projection(&bytes[..cut]).is_err());
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode_projection(&longer).is_err());
    // The first piece's source tag made unknown.
    let mut bad = bytes.clone();
    bad[PROJECTION_MAGIC.len() + 4] = 7;
    assert!(decode_projection(&bad).is_err());
    assert!(decode_projection(&encode_body(&block)).is_err());
}

/// Banded pipes (design 1448), on an analytic anchor (one whose whole
/// turn folds) and on a rail, round-trip as tag 14 with their bands.
#[test]
fn banded_pipes_round_trip() {
    use crate::geom::pipe::tests::{folding_ring, on_spline_plane};
    let (raw, away) = folding_ring();
    let ring = raw.banded([away.min(0.0), away.max(0.0)]).unwrap();
    let rail = on_spline_plane().banded([-0.5, 0.5]).unwrap();
    let mut b = tetrahedron();
    for p in [&ring, &rail] {
        b.add_surface(Surface::Pipe(Arc::new(p.clone())));
    }
    let d = round_trip(&b);
    let bands: Vec<_> = d
        .surfaces
        .live()
        .filter_map(|(_, s)| match s {
            Surface::Pipe(p) => Some((p.band(), p.rail().is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(
        bands,
        [(ring.band(), false), (rail.band(), true)],
        "each band kept, on its anchor"
    );
}
