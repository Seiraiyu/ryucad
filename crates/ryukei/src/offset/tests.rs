use super::classify::{Class, Plan};
use super::edges::EdgeGeo;
use super::vertices::FillEnd;
use super::*;
use crate::geom::{Curve, Line2, Point2, Point3, Rigid, Surface, Vector3};
use crate::name::Derive;
use crate::name::{FaceRole, Role};
use crate::primitive;
use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use crate::topo::{EdgeId, VertexId};
use crate::{OffsetCase, OffsetError};

const K: OpKey = OpKey(1);

fn by(d: f64) -> OffsetSpec {
    OffsetSpec {
        distance: d,
        faces: Vec::new(),
    }
}

fn block() -> Body {
    primitive::block(K, 1.0, 0.6, 0.4, &Rigid::IDENTITY)
        .unwrap()
        .0
}

/// `[0, 2] × [0, 2]` less `[1, 2] × [1, 2]`, `h` high.
pub(crate) fn l_block(h: f64) -> Body {
    let pts = [
        (0.0, 0.0),
        (2.0, 0.0),
        (2.0, 1.0),
        (1.0, 1.0),
        (1.0, 2.0),
        (0.0, 2.0),
    ];
    let segments = (0..6)
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % 6]);
            let (p, q) = (Point2::new(p.0, p.1), Point2::new(q.0, q.1));
            Segment {
                key: SegmentKey(10 + i as u128),
                curve: crate::geom::Curve2::Line2(Line2::through(p, q).unwrap()),
                t0: 0.0,
                t1: p.distance(q),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: crate::geom::Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    extrude(K, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
        .unwrap()
        .0
}

/// The L's upright edge at its reflex corner.
fn reflex(b: &Body) -> EdgeId {
    b.edges()
        .find(|&e| {
            let x = &b.edges[e];
            let (p, q) = (b.vertices[x.start].point, b.vertices[x.end].point);
            p.x == 1.0 && p.y == 1.0 && q.x == 1.0 && q.y == 1.0
        })
        .expect("the reflex edge")
}

/// The vertex of `b` at `p`.
fn vertex_at(b: &Body, p: Point3) -> VertexId {
    b.vertices()
        .find(|&v| b.vertices[v].point.distance(p) < 1e-12)
        .expect("a vertex there")
}

fn classes(b: &Body, d: f64) -> Vec<Class> {
    let plan = planned(b, &by(d)).unwrap();
    plan.edges.iter().map(|e| plan.class[e].0).collect()
}

fn planned<'a>(b: &'a Body, spec: &OffsetSpec) -> Result<Plan<'a>, Error> {
    // unmetered: a unit test
    Plan::new(b, spec, &Meter::free())
}

#[test]
fn a_boxs_edges_open_outwards_and_close_inwards() {
    let b = block();
    assert!(classes(&b, 0.1).iter().all(|&c| c == Class::Opening));
    assert!(classes(&b, -0.1).iter().all(|&c| c == Class::Closing));
}

#[test]
fn an_ls_reflex_edge_closes_outwards() {
    let b = l_block(0.5);
    let plan = planned(&b, &by(0.1)).unwrap();
    assert_eq!(plan.class[&reflex(&b)].0, Class::Closing);
    let plan = planned(&b, &by(-0.1)).unwrap();
    assert_eq!(plan.class[&reflex(&b)].0, Class::Opening);
}

#[test]
fn faces_at_their_own_distances() {
    let b = block();
    let top = Name::derive(K, Role::Face(FaceRole::PlusZ), &[]);
    // A face held still closes every edge it shares with moving ones.
    let spec = OffsetSpec {
        distance: 0.1,
        faces: vec![(top, 0.0)],
    };
    let plan = planned(&b, &spec).unwrap();
    let on_top = |e: EdgeId| {
        plan.fins(e)
            .iter()
            .any(|&f| b.faces[plan.face_of(f)].name == top)
    };
    for &e in &plan.edges {
        let want = if on_top(e) {
            Class::Closing
        } else {
            Class::Opening
        };
        assert_eq!(plan.class[&e].0, want);
    }
    // Every face still: kept, and refused as no offset at all.
    assert_eq!(
        planned(&b, &by(0.0)).err(),
        Some(OffsetError::BadDistance.into())
    );
    let twice = OffsetSpec {
        distance: 0.1,
        faces: vec![(top, 0.0), (top, 0.2)],
    };
    assert_eq!(
        planned(&b, &twice).err(),
        Some(OffsetError::NoSuchFace { face: top }.into())
    );
    assert_eq!(
        planned(&b, &by(1e-9)).err(),
        Some(OffsetError::BadDistance.into())
    );
}

#[test]
fn a_rounded_edges_rails_are_smooth() {
    let b = block();
    let e = Name::derive(K, Role::Edge, &{
        let mut f = [
            Name::derive(K, Role::Face(FaceRole::PlusX), &[]),
            Name::derive(K, Role::Face(FaceRole::PlusZ), &[]),
        ];
        f.sort();
        f
    });
    let blends = [crate::blend::EdgeBlend {
        edge: e,
        kind: crate::blend::BlendKind::Fillet { radius: 0.1 },
    }];
    let (r, _) = crate::blend::blend(OpKey(2), &b, &blends).unwrap();
    let plan = planned(&r, &by(0.05)).unwrap();
    let smooth: Vec<f64> = plan
        .class
        .values()
        .filter(|c| c.0 == Class::Smooth)
        .map(|c| c.1)
        .collect();
    // The fillet's two rails.
    assert_eq!(smooth.len(), 2);
    assert!(smooth.iter().all(|&g| g <= classify::SMOOTH_GAP));
}

#[test]
fn a_cylinder_shrunk_past_its_axis_collapses() {
    let (c, _) = primitive::cylinder(K, 0.3, 1.0, &Rigid::IDENTITY).unwrap();
    let side = Name::derive(K, Role::Face(FaceRole::Side), &[]);
    assert_eq!(
        planned(&c, &by(-0.3)).err(),
        Some(OffsetError::FaceCollapses { face: side }.into())
    );
}

#[test]
fn a_boxs_edges_fill_with_cylinders_or_meet_on_lines() {
    let b = block();
    let plan = planned(&b, &by(0.1)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    for (&e, g) in &geo {
        let EdgeGeo::Open { rails, fill, .. } = g else {
            panic!("an opening edge");
        };
        let Surface::Cylinder(c) = fill else {
            panic!("a cylinder");
        };
        assert_eq!(c.radius(), 0.1);
        // Each rail is the edge moved along its face's normal, exactly.
        let edge = &b.edges[e];
        for (k, r) in rails.iter().enumerate() {
            assert!(matches!(r.curve, Curve::Line(_)));
            let fin = plan.fins(e)[k];
            let t = edge.interval[0];
            let want = b.curves[edge.curve].point(t) + plan.normal(fin, t) * 0.1;
            assert!(r.curve.point(t).distance(want) < 1e-15);
        }
    }
    let plan = planned(&b, &by(-0.1)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    for g in geo.values() {
        let EdgeGeo::One(c) = g else {
            panic!("a closing edge");
        };
        assert!(matches!(c.curve, Curve::Line(_)));
    }
}

#[test]
fn a_cylinders_rims_fill_with_tori() {
    let (c, _) = primitive::cylinder(K, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let plan = planned(&c, &by(0.05)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    for g in geo.values() {
        let EdgeGeo::Open { rails, fill, .. } = g else {
            panic!("an opening rim");
        };
        assert!(matches!(fill, Surface::Torus(_)));
        assert!(rails.iter().all(|r| matches!(r.curve, Curve::Circle(_))));
    }
    // A rim of a cylinder thinner than the distance rolls the band of a
    // spindle torus between its rails: an arc turned about the axis.
    let (thin, _) = primitive::cylinder(K, 0.04, 0.5, &Rigid::IDENTITY).unwrap();
    let plan = planned(&thin, &by(0.05)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    for g in geo.values() {
        let EdgeGeo::Open { fill, spindle, .. } = g else {
            panic!("an opening rim");
        };
        assert!(matches!(fill, Surface::Revolution(_)));
        assert!(spindle.is_none());
    }
}

#[test]
fn vertex_classes() {
    let b = block();
    // Grown, a corner is a sphere with three arcs.
    let plan = planned(&b, &by(0.1)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    // unmetered: a test
    let vg = vertices::vertices(&plan, &geo, &crate::work::Meter::free()).unwrap();
    let corner = &vg[&vertex_at(&b, Point3::ORIGIN)];
    assert!(!corner.kept);
    assert_eq!(corner.points.len(), 3);
    assert_eq!(corner.edges.len(), 3);
    let (s, _, lp) = corner.sphere.as_ref().unwrap();
    assert!(matches!(s, Surface::Sphere(_)));
    assert_eq!(lp.len(), 3);
    // Shrunk, it is one point, where three planes meet.
    let plan = planned(&b, &by(-0.1)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    // unmetered: a test
    let vg = vertices::vertices(&plan, &geo, &crate::work::Meter::free()).unwrap();
    let corner = &vg[&vertex_at(&b, Point3::ORIGIN)];
    assert!(corner.kept);
    assert!(corner.points[0].distance(Point3::new(0.1, 0.1, 0.1)) < 1e-15);
    // A cylinder's rims, grown: each torus wraps round at its vertex.
    let (c, _) = primitive::cylinder(K, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let plan = planned(&c, &by(0.05)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    // unmetered: a test
    let vg = vertices::vertices(&plan, &geo, &crate::work::Meter::free()).unwrap();
    for g in vg.values() {
        assert_eq!(g.points.len(), 2);
        assert!(g.fill_ends.values().all(|f| matches!(f, FillEnd::Wraps)));
    }
}

#[test]
fn an_ls_inner_corner_mixes() {
    let h = 0.5;
    let b = l_block(h);
    let top = vertex_at(&b, Point3::new(1.0, 1.0, h));
    // Shrunk, the reflex edge's quarter cylinder ends on the top's offset:
    // an arc there, two points.
    let plan = planned(&b, &by(-0.1)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    // unmetered: a test
    let vg = vertices::vertices(&plan, &geo, &crate::work::Meter::free()).unwrap();
    let g = &vg[&top];
    assert_eq!((g.points.len(), g.edges.len(), g.inserts.len()), (2, 1, 1));
    let end = &g.edges[0];
    assert!(matches!(end.curve, Curve::Circle(_)));
    for p in &g.points {
        assert!((p.z - (h - 0.1)).abs() < 1e-12);
    }
    // Grown, the top edges' cylinders trim each other down to where the
    // sides' offsets meet.
    let plan = planned(&b, &by(0.1)).unwrap();
    // unmetered: a test
    let geo = edges::curves(&plan, &crate::work::Meter::free()).unwrap();
    // unmetered: a test
    let vg = vertices::vertices(&plan, &geo, &crate::work::Meter::free()).unwrap();
    let g = &vg[&top];
    assert_eq!((g.points.len(), g.edges.len()), (2, 1));
    assert!(g.points[0].distance(Point3::new(1.0, 1.0, h + 0.1)) < 1e-12);
    assert!(g.points[1].distance(Point3::new(1.1, 1.1, h)) < 1e-9);
}

#[test]
fn a_cones_apex_is_refused() {
    let (c, _) = primitive::cone(K, 0.3, 0.5, &Rigid::IDENTITY).unwrap();
    let side = Name::derive(K, Role::Face(FaceRole::Side), &[]);
    assert_eq!(
        offset_body(OpKey(2), &c, &by(0.05)).err(),
        Some(
            OffsetError::Unsupported {
                at: side,
                case: OffsetCase::LoneVertex
            }
            .into()
        )
    );
}
/// A box with every edge rounded, shrunk past its radius: the envelope
/// keeps every fillet and corner ball inverted, and builds sound though
/// its faces cross.
#[test]
fn a_rounded_boxs_envelope_keeps_its_fillets_inverted() {
    use super::classify::{Mode, Plan};
    use crate::blend::{BlendKind, EdgeBlend, blend};
    use crate::name::{FaceRole, Name, OpKey, Role};
    use crate::primitive;
    let k = OpKey(0xc0);
    let (bx, _) = primitive::block(k, 1.0, 0.6, 0.4, &crate::geom::Rigid::IDENTITY).unwrap();
    let roles = [
        FaceRole::PlusX,
        FaceRole::MinusX,
        FaceRole::PlusY,
        FaceRole::MinusY,
        FaceRole::PlusZ,
        FaceRole::MinusZ,
    ];
    let face = |r: FaceRole| Name::derive(k, Role::Face(r), &[]);
    let mut blends = Vec::new();
    for (i, &a) in roles.iter().enumerate() {
        for &b in &roles[i + 1..] {
            if i % 2 == 0 && b == roles[i + 1] {
                continue;
            }
            let mut f = [face(a), face(b)];
            f.sort();
            blends.push(EdgeBlend {
                edge: Name::derive(k, Role::Edge, &f),
                kind: BlendKind::Fillet { radius: 0.1 },
            });
        }
    }
    let (b, _) = blend(OpKey(0xc5), &bx, &blends).unwrap();
    let spec = super::OffsetSpec {
        distance: -0.15,
        faces: Vec::new(),
    };
    let plan = Plan::with_ways(
        &b,
        &spec,
        Mode::Envelope,
        &std::collections::BTreeMap::new(),
        &Meter::free(), // unmetered: a unit test
    )
    .unwrap();
    // 12 fillet cylinders and 8 corner spheres.
    assert_eq!(plan.inversions.len(), 20);
    let m = crate::work::Meter::free(); // unmetered: a test
    let geo = super::edges::curves(&plan, &m).unwrap();
    let vgeo = super::vertices::vertices(&plan, &geo, &m).unwrap();
    let (env, _) = super::build::build(
        OpKey(0xc1),
        &super::build::Side {
            plan: &plan,
            geo: &geo,
            vgeo: &vgeo,
            rails: &Default::default(),
            flip: false,
        },
        &m,
    )
    .unwrap();
    assert_eq!(crate::check::check(&env), []);
    assert_eq!(env.counts().faces, b.counts().faces);
    // The local plan refuses it.
    assert!(matches!(
        planned(&b, &spec),
        Err(crate::Error::InvalidOffset(
            crate::OffsetError::FaceCollapses { .. }
        ))
    ));
}
/// A tray with upright fillets smaller than the distance: the fills
/// about its fillets' rims are spindle tori, each split at its pole into
/// two surfaces of revolution, and the envelope builds sound.
#[test]
fn a_trays_envelope_splits_its_spindles_at_their_poles() {
    use super::classify::{Mode, Plan};
    use crate::blend::{BlendKind, EdgeBlend, blend};
    use crate::geom::Surface;
    use crate::name::{FaceRole, Name, OpKey, Role};
    use crate::primitive;
    let k = OpKey(0xc0);
    let (bx, _) = primitive::block(k, 1.0, 0.6, 0.4, &crate::geom::Rigid::IDENTITY).unwrap();
    let face = |r: FaceRole| Name::derive(k, Role::Face(r), &[]);
    let blends: Vec<EdgeBlend> = [
        (FaceRole::PlusX, FaceRole::PlusY),
        (FaceRole::PlusX, FaceRole::MinusY),
        (FaceRole::MinusX, FaceRole::PlusY),
        (FaceRole::MinusX, FaceRole::MinusY),
    ]
    .iter()
    .map(|&(a, b)| {
        let mut f = [face(a), face(b)];
        f.sort();
        EdgeBlend {
            edge: Name::derive(k, Role::Edge, &f),
            kind: BlendKind::Fillet { radius: 0.05 },
        }
    })
    .collect();
    let (b, _) = blend(OpKey(0xc8), &bx, &blends).unwrap();
    let spec = super::OffsetSpec {
        distance: -0.08,
        faces: Vec::new(),
    };
    let plan = Plan::with_ways(
        &b,
        &spec,
        Mode::Envelope,
        &std::collections::BTreeMap::new(),
        &Meter::free(), // unmetered: a unit test
    )
    .unwrap();
    let m = crate::work::Meter::free(); // unmetered: a test
    let geo = super::edges::curves(&plan, &m).unwrap();
    let spindles = geo
        .values()
        .filter(|g| {
            matches!(
                g,
                super::edges::EdgeGeo::Open {
                    spindle: Some(_),
                    ..
                }
            )
        })
        .count();
    // Each fillet's rims at the top and the bottom.
    assert_eq!(spindles, 8);
    let vgeo = super::vertices::vertices(&plan, &geo, &m).unwrap();
    let (env, _) = super::build::build(
        OpKey(0xc1),
        &super::build::Side {
            plan: &plan,
            geo: &geo,
            vgeo: &vgeo,
            rails: &Default::default(),
            flip: false,
        },
        &m,
    )
    .unwrap();
    assert_eq!(crate::check::check(&env), []);
    let revolutions = env
        .faces()
        .filter(|&f| matches!(env.surfaces[env.faces[f].surface], Surface::Revolution(_)))
        .count();
    assert_eq!(revolutions, 16);
}
/// Corners on a sphere: three turning one way bound one face; four
/// alternating above and below the equator, as a saddle's normals do,
/// overlap, and the fan from the best apex has triangles both ways.
#[test]
fn a_saddles_arcs_need_a_fan() {
    use super::vertices::fan_apex;
    use crate::geom::Vector3;
    let one_way = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let (_, signs, worst) = fan_apex(&one_way).unwrap();
    assert!(worst > 0.5);
    assert_eq!(signs, [false, true]);
    let saddle = [
        Vector3::new(1.0, 0.0, 0.5),
        Vector3::new(0.0, 1.0, -0.5),
        Vector3::new(-1.0, 0.0, 0.5),
        Vector3::new(0.0, -1.0, -0.5),
        Vector3::new(0.7, -0.7, 0.9),
    ];
    let (_, signs, _) = fan_apex(&saddle).unwrap();
    assert_eq!(signs, [true, true]);
}

/// An offset plan's estimates are the old expressions, bit for bit.
#[test]
fn an_offset_plans_goes_and_reach_are_the_old_ones() {
    let b = block();
    let top = Name::derive(K, Role::Face(FaceRole::PlusZ), &[]);
    let spec = OffsetSpec {
        distance: 0.05,
        faces: vec![(top, 0.2)],
    };
    let plan = planned(&b, &spec).unwrap();
    for &e in &plan.edges {
        let fins = plan.fins(e);
        let [t0, t1] = b.edges[e].interval;
        let t = (t0 + t1) / 2.0;
        let p = b.curves[b.edges[e].curve].point(t);
        let ds = fins.map(|f| plan.d(plan.face_of(f)));
        let old =
            super::edges::moved_point(p, [plan.normal(fins[0], t), plan.normal(fins[1], t)], ds);
        let new = plan.goes(fins, p, t);
        assert_eq!(
            (new.x.to_bits(), new.y.to_bits(), new.z.to_bits()),
            (old.x.to_bits(), old.y.to_bits(), old.z.to_bits())
        );
        assert_eq!(
            plan.reach_of(e).to_bits(),
            ds[0].abs().max(ds[1].abs()).to_bits()
        );
    }
}

/// A tweak plan's estimate for a raised top and a kept side is the
/// edge's point raised.
#[test]
fn a_tweak_plan_estimates_where_a_raised_tops_edge_goes() {
    use crate::tweak::Motion;
    let b = block();
    let top = b
        .faces()
        .find(|&f| b.faces[f].name == Name::derive(K, Role::Face(FaceRole::PlusZ), &[]))
        .unwrap();
    let up = Rigid::translation(Vector3::new(0.0, 0.0, 0.1));
    let mut motion = std::collections::BTreeMap::new();
    motion.insert(top, Motion::Rigid(up));
    let surface = b
        .faces()
        .map(|f| {
            let s = &b.surfaces[b.faces[f].surface];
            (
                f,
                if f == top {
                    s.transformed(&up)
                } else {
                    s.clone()
                },
            )
        })
        .collect();
    let plan = Plan::for_tweak(&b, motion, surface, Default::default(), Default::default());
    let e = plan
        .edges
        .iter()
        .copied()
        .find(|&e| {
            let [a, c] = plan.fins(e).map(|f| plan.face_of(f));
            (a == top) != (c == top)
        })
        .unwrap();
    let fins = plan.fins(e);
    let [t0, t1] = b.edges[e].interval;
    let t = (t0 + t1) / 2.0;
    let p = b.curves[b.edges[e].curve].point(t);
    assert!(
        plan.goes(fins, p, t)
            .distance(p + Vector3::new(0.0, 0.0, 0.1))
            < 1e-15
    );
    assert!((plan.reach_of(e) - 0.1).abs() < 1e-12);
}
