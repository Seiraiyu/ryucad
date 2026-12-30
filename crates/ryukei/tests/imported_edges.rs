//! Operations on bodies with edges as imported files have them (#2498),
//! which must build what they can. An edge's tolerance may be about as
//! long as the gap between its two vertices: that is where it nearly
//! closes, not a crossing. And an edge may truly run back along itself
//! for part of a micrometre, as two bodies of Voron V0.2R1 have: that is
//! a fault the check reports, but not of an edit that didn't make it.

use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::check::{Fault, check, check_intersections};
use ryukei::euler::{set_curve, set_edge_tolerance, set_pcurve, set_vertex_tolerance};
use ryukei::geom::{
    Curve, Curve2, Frame, KnotVector, Line2, NurbsCurve, NurbsCurve2, Point2, Rigid, Surface,
    Vector3,
};
use ryukei::name::{Derive, FaceRole, Name, OpKey, Role, ToolKey};
use ryukei::offset::{OffsetSpec, ThickenSpec, offset_body, thicken};
use ryukei::sheet::extract;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use ryukei::tol::Tolerance;
use ryukei::topo::{Body, Pcurve};
use ryukei::tweak::{
    MoveSpec, OffsetFacesSpec, ReplaceSpec, Topology, move_faces, offset_faces, replace_faces,
};
use std::sync::Arc;

const REACH: f64 = 1.69e-6;

/// The spline through `pts` and the line that closes it, 10 mm tall, the
/// spline's edges as loose as a file's gaps leave them; and its top.
fn solid(pts: Vec<Point2>) -> (Body, Name) {
    let n = pts.len() - 2;
    let knots: Vec<f64> = (0..=n).map(|k| k as f64).collect();
    let mut mults = vec![1; n + 1];
    mults[0] = 3;
    mults[n] = 3;
    let (start, end) = (pts[0], pts[pts.len() - 1]);
    let kv = KnotVector::clamped(2, &knots, &mults).unwrap();
    let spline = NurbsCurve2::new(kv, pts, None).unwrap();
    let segment = |k: u128, curve: Curve2, t1: f64| Segment {
        key: SegmentKey(k),
        curve,
        t0: 0.0,
        t1,
    };
    let line = Line2::new(end, start - end).unwrap();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                segment(1, Curve2::Nurbs2(Arc::new(spline)), n as f64),
                segment(2, Curve2::Line2(line), start.distance(end)),
            ],
        }],
    })
    .unwrap();
    let up = Vector3::new(0.0, 0.0, 1.0);
    let (mut b, _) = extrude(OpKey(1), &profile, up, 0.0, 0.01).unwrap();
    let loose = Tolerance::new(REACH).unwrap();
    for e in b.edges().collect::<Vec<_>>() {
        let x = b.edge(e).unwrap().clone();
        if matches!(b.curve(x.curve), Some(Curve::Nurbs(_))) {
            set_edge_tolerance(&mut b, e, loose).unwrap();
            for v in [x.start, x.end] {
                set_vertex_tolerance(&mut b, v, loose).unwrap();
            }
        }
    }
    assert_eq!(check(&b), []);
    let top = b
        .faces()
        .map(|f| b.face(f).unwrap())
        .find(|f| match b.surface(f.surface) {
            Some(Surface::Plane(p)) => p.frame().origin().z > 0.005,
            _ => false,
        })
        .unwrap()
        .name;
    (b, top)
}

/// A wing section of `size` whose ends are `times` the tolerance apart,
/// turned off the axes.
fn section(size: f64, times: f64) -> Vec<Point2> {
    let gap = times * REACH;
    let side = [0.0, 0.05, 0.2, 0.5, 0.8];
    let up = side.map(|x| (x * size, 0.15 * x * size + gap / 2.0));
    let down = side.map(|x| (x * size, -0.15 * x * size - gap / 2.0));
    up.into_iter()
        .chain([(1.05 * size, 0.0)])
        .chain(down.into_iter().rev())
        .map(|(x, y)| Point2::new(0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y))
        .collect()
}

#[test]
fn an_edge_that_nearly_closes_refuses_nothing() {
    let up = Rigid::translation(Vector3::new(0.0, 0.0, 1e-3));
    for size in [0.005, 0.1] {
        for times in [1.01, 1.3] {
            let what = format!("{size} {times}");
            let (b, top) = solid(section(size, times));
            assert_eq!(check_intersections(&b), [], "{what}");
            let face = b.face(b.faces().find(|&f| b.face(f).unwrap().name == top).unwrap());
            let raised = b.surface(face.unwrap().surface).unwrap().transformed(&up);
            let made = [
                offset_faces(
                    OpKey(2),
                    &b,
                    &OffsetFacesSpec {
                        faces: vec![(top, 1e-3)],
                        tangent: false,
                        topology: Topology::Keep,
                        blends: Default::default(),
                    },
                ),
                move_faces(
                    OpKey(3),
                    &b,
                    &MoveSpec {
                        faces: vec![top],
                        motion: up,
                        tangent: false,
                        topology: Topology::Keep,
                        blends: Default::default(),
                    },
                ),
                replace_faces(
                    OpKey(4),
                    &b,
                    &ReplaceSpec {
                        faces: vec![(top, raised)],
                        topology: Topology::Keep,
                        blends: Default::default(),
                    },
                ),
                offset_body(
                    OpKey(5),
                    &b,
                    &OffsetSpec {
                        distance: 0.0,
                        faces: vec![(top, 1e-3)],
                    },
                ),
            ];
            for (k, made) in made.into_iter().enumerate() {
                let (o, _) = made.unwrap_or_else(|e| panic!("{what}, {k}: {e:?}"));
                assert_eq!(check(&o), [], "{what}, {k}");
                assert_eq!(check_intersections(&o), [], "{what}, {k}");
            }
            let (sheet, _) = extract(OpKey(6), &b, &[top]).unwrap();
            let spec = ThickenSpec {
                front: 1e-3,
                back: 0.0,
                faces: Vec::new(),
            };
            let (o, _) = thicken(OpKey(7), &sheet, &spec)
                .unwrap_or_else(|e| panic!("{what}, thickened: {e:?}"));
            assert_eq!(check_intersections(&o), [], "{what}, thickened");
        }
    }
}

fn side(r: FaceRole) -> Name {
    Name::derive(OpKey(1), Role::Face(r), &[])
}

/// A 30 × 20 × 10 mm block with a 5 mm deep pocket in its top, the edge
/// between its bottom and its front run back along itself by `back`.
fn folded(back: f64) -> Body {
    let middle = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
    let (block, _) =
        ryukei::primitive::block(OpKey(1), 0.03, 0.02, 0.01, &Rigid::IDENTITY).unwrap();
    let (pocket, _) =
        ryukei::primitive::block(OpKey(8), 0.01, 0.01, 0.01, &middle(0.01, 0.005, 0.005)).unwrap();
    let tool = Tool {
        key: ToolKey(1),
        body: &pocket,
        place: Rigid::IDENTITY,
    };
    let (mut b, _) = boolean(OpKey(9), BooleanOp::Subtract, &block, &[tool]).unwrap();
    let ends = [FaceRole::MinusZ, FaceRole::MinusY].map(side);
    let faces = |b: &Body, e| -> Vec<Name> {
        b.edge_fins(e)
            .map(|f| {
                let l = b.loop_(b.fin(f).unwrap().loop_).unwrap();
                b.face(l.face).unwrap().name
            })
            .collect()
    };
    let e = b
        .edges()
        .find(|&e| ends.iter().all(|n| faces(&b, e).contains(n)))
        .unwrap();
    let x = b.edge(e).unwrap().clone();
    let [p, q] = [x.start, x.end].map(|v| b.vertex(v).unwrap().point);
    let long = p.distance(q);
    let at = |s: f64| p + (q - p) * (s / long);
    let h = long / 2.0;
    let on = [0.4 * h, h, h + back, h - back, h, 1.5 * h];
    let pts: Vec<_> = [p].into_iter().chain(on.map(at)).chain([q]).collect();
    let knots = [0., 1., 2., 3., 4., 5., 6.];
    let kv = KnotVector::clamped(2, &knots, &[3, 1, 1, 1, 1, 1, 3]).unwrap();
    let c = NurbsCurve::new(kv.clone(), pts.clone(), None).unwrap();
    let c = b.add_curve(Curve::Nurbs(Arc::new(c)));
    set_curve(&mut b, e, c, [0.0, 6.0]).unwrap();
    for f in b.edge_fins(e).collect::<Vec<_>>() {
        let face = b.loop_(b.fin(f).unwrap().loop_).unwrap().face;
        let s = b.surface(b.face(face).unwrap().surface).unwrap().clone();
        let uv = pts.iter().map(|&p| s.project(p).param);
        let uv = uv.map(|(u, v)| Point2::new(u, v)).collect();
        let c = NurbsCurve2::new(kv.clone(), uv, None).unwrap();
        let curve = b.add_curve2(Curve2::Nurbs2(Arc::new(c)));
        let map = [0.0, 1.0];
        set_pcurve(&mut b, f, Some(Pcurve { curve, map })).unwrap();
    }
    assert_eq!(check(&b), []);
    b
}

/// Only an edge that meets itself, and the check says so.
fn only_folded(b: &Body) {
    assert_eq!(check(b), []);
    let faults = check_intersections(b);
    assert!(
        matches!(faults[..], [Fault::EdgeMeetsItself { .. }]),
        "{faults:?}"
    );
}

#[test]
fn an_edit_isnt_refused_for_a_fold_it_didnt_make() {
    for back in [3e-7, 1e-4] {
        let b = folded(back);
        only_folded(&b);
        for topology in [Topology::Keep, Topology::Change] {
            let offset = |r: FaceRole, d: f64| {
                let spec = OffsetFacesSpec {
                    faces: vec![(side(r), d)],
                    tangent: false,
                    topology,
                    blends: Default::default(),
                };
                offset_faces(OpKey(2), &b, &spec).unwrap().0
            };
            let moved = |roles: &[FaceRole], by: [f64; 3]| {
                let spec = MoveSpec {
                    faces: roles.iter().map(|&r| side(r)).collect(),
                    motion: Rigid::translation(Vector3::new(by[0], by[1], by[2])),
                    tangent: false,
                    topology,
                    blends: Default::default(),
                };
                move_faces(OpKey(3), &b, &spec)
            };
            // Away from the fold, the edge as it was.
            only_folded(&offset(FaceRole::PlusZ, 1e-3));
            only_folded(&offset(FaceRole::PlusY, 1e-3));
            // Its two faces, and the fold with them.
            let both = [FaceRole::MinusZ, FaceRole::MinusY];
            only_folded(&moved(&both, [0.0, -1e-3, -1e-3]).unwrap().0);
            // Carried so far that its face meets the pocket's floor.
            assert!(moved(&both, [0.0, 0.0, 7e-3]).is_err());
        }
        let spec = OffsetSpec {
            distance: 0.0,
            faces: vec![(side(FaceRole::PlusZ), 1e-3)],
        };
        only_folded(&offset_body(OpKey(4), &b, &spec).unwrap().0);
        let (sheet, _) = extract(OpKey(5), &b, &[side(FaceRole::MinusZ)]).unwrap();
        let spec = OffsetSpec {
            distance: 1e-3,
            faces: Vec::new(),
        };
        let (o, _) = offset_body(OpKey(6), &sheet, &spec).unwrap();
        assert_eq!(check(&o), []);
    }
}
