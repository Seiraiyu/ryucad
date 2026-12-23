//! Fillets against exact volumes: every result passes the checker and
//! the self-intersection check, meshes without faults, and encloses the
//! volume it should.

use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::check::{check, check_intersections};
use ryukei::geom::Rigid;
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::Derive;
use ryukei::name::{FaceRole, Name, OpKey, Role};
use ryukei::primitive;
use ryukei::topo::Body;
use std::f64::consts::PI;

const K: OpKey = OpKey(0xb0);

/// The volume a sound body's mesh encloses.
fn volume(b: &Body, chord: f64) -> f64 {
    assert_eq!(check(b), []);
    let m = tessellate(b, &MeshParams::new(chord, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

fn near(got: f64, want: f64, tol: f64) {
    assert!((got - want).abs() <= tol, "{got} against {want}");
}

fn fillet(edge: Name, radius: f64) -> EdgeBlend {
    EdgeBlend {
        edge,
        kind: BlendKind::Fillet { radius },
    }
}

/// A primitive's edge between two faces.
fn edge(key: OpKey, a: FaceRole, b: FaceRole) -> Name {
    let mut f = [
        Name::derive(key, Role::Face(a), &[]),
        Name::derive(key, Role::Face(b), &[]),
    ];
    f.sort();
    Name::derive(key, Role::Edge, &f)
}

/// The area of the corner a fillet of radius `r` takes from a square
/// edge, and how far its centroid is from the edge along each face.
fn corner(r: f64) -> (f64, f64) {
    (
        (1.0 - PI / 4.0) * r * r,
        r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI),
    )
}

#[test]
fn one_edge_of_a_box() {
    let k = OpKey(1);
    let b = primitive::block(k, 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let (r, _) = blend(
        K,
        &b,
        &[fillet(edge(k, FaceRole::PlusX, FaceRole::PlusZ), 0.25)],
    )
    .unwrap();
    assert_eq!(check_intersections(&r), []);
    let c = r.counts();
    assert_eq!((c.faces, c.edges, c.vertices), (7, 15, 10));
    let (area, _) = corner(0.25);
    near(volume(&r, 1e-5), 6.0 - area * 2.0, 1e-5);
}

#[test]
fn a_cylinders_rim() {
    let b = primitive::cylinder(OpKey(1), 1.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rim = b.edges().next().unwrap();
    let (r, _) = blend(K, &b, &[fillet(b.edge(rim).unwrap().name, 0.2)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let (area, d) = corner(0.2);
    near(volume(&r, 1e-5), PI - 2.0 * PI * (1.0 - d) * area, 2e-4);
}

/// A plate 4 × 4 × 1 with a hole of radius 0.5 through its middle.
fn plate() -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Vector3;
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &rod,
        place: Rigid::translation(Vector3::new(2.0, 2.0, -1.0)),
    };
    boolean(OpKey(3), BooleanOp::Subtract, &plate, &[tool])
        .unwrap()
        .0
}

/// The circular edges of a body at height `z`.
fn circles_at(b: &Body, z: f64) -> Vec<Name> {
    use ryukei::geom::Curve;
    b.edges()
        .filter(|&e| {
            let ed = b.edge(e).unwrap();
            matches!(b.curve(ed.curve), Some(Curve::Circle(c)) if (c.frame().origin().z - z).abs() < 1e-9)
        })
        .map(|e| b.edge(e).unwrap().name)
        .collect()
}

#[test]
fn a_holes_rim() {
    let b = plate();
    let rim = circles_at(&b, 1.0);
    assert_eq!(rim.len(), 1);
    let (r, _) = blend(K, &b, &[fillet(rim[0], 0.2)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let (area, d) = corner(0.2);
    // The ring the fillet removes has its centroid at radius 0.5 + d.
    near(
        volume(&r, 1e-5),
        16.0 - PI * 0.25 - 2.0 * PI * (0.5 + d) * area,
        2e-4,
    );
}

/// A plate 1 × 1 × 0.2 drilled through its middle by a circle of radius
/// 0.1 made of two arcs, as NIST FTC 09's holes are: the hole's wall is
/// two half cylinders on one circle, and its rim two half circles (#723).
fn halved_hole() -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Point2, Vector2, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let plate = primitive::block(OpKey(1), 1.0, 1.0, 0.2, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let arc = |key: u128, t0: f64| {
        let f = Frame2::new(Point2::new(0.5, 0.5), Vector2::new(1.0, 0.0), true).unwrap();
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Circle2(Circle2::new(f, 0.1).unwrap()),
            t0,
            t1: t0 + PI,
        }
    };
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![arc(11, 0.0), arc(12, PI)],
        }],
    })
    .unwrap();
    let rod = extrude(OpKey(2), &profile, Vector3::new(0.0, 0.0, 1.0), -0.5, 0.7)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &rod,
        place: Rigid::IDENTITY,
    };
    boolean(OpKey(3), BooleanOp::Subtract, &plate, &[tool])
        .unwrap()
        .0
}

#[test]
fn a_halved_holes_rim_is_filleted() {
    let b = halved_hole();
    let rim = circles_at(&b, 0.2);
    assert_eq!(rim.len(), 2, "the rim is two half circles");
    let (r, _) = blend(K, &b, &[fillet(rim[0], 0.02), fillet(rim[1], 0.02)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let (area, d) = corner(0.02);
    near(
        volume(&r, 1e-5),
        0.2 - PI * 0.01 * 0.2 - 2.0 * PI * (0.1 + d) * area,
        2e-6,
    );
}

#[test]
fn a_halved_holes_rim_is_chamfered() {
    use ryukei::blend::Chamfer;
    let b = halved_hole();
    let rim = circles_at(&b, 0.2);
    assert_eq!(rim.len(), 2, "the rim is two half circles");
    let chamfer = |edge| EdgeBlend {
        edge,
        kind: BlendKind::Chamfer(Chamfer::Equal { distance: 0.02 }),
    };
    let (r, _) = blend(K, &b, &[chamfer(rim[0]), chamfer(rim[1])]).unwrap();
    assert_eq!(check_intersections(&r), []);
    // A right triangle of legs 0.02, its centroid 0.02 / 3 out from the wall.
    let area = 0.02 * 0.02 / 2.0;
    near(
        volume(&r, 1e-5),
        0.2 - PI * 0.01 * 0.2 - 2.0 * PI * (0.1 + 0.02 / 3.0) * area,
        2e-6,
    );
}

/// The same plate drilled by a stadium (two lines of 0.2 and two half
/// circles of radius 0.1): smooth joins round a hole's rim, an inner
/// loop, each between faces on their own surfaces (#723).
#[test]
fn a_stadium_holes_rim_is_filleted() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::f64::consts::FRAC_PI_2;
    let plate = primitive::block(OpKey(1), 1.0, 1.0, 0.2, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let line = |key: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let arc = |key: u128, x: f64, t0: f64| {
        let f = Frame2::new(Point2::new(x, 0.5), Vector2::new(1.0, 0.0), true).unwrap();
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Circle2(Circle2::new(f, 0.1).unwrap()),
            t0,
            t1: t0 + PI,
        }
    };
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, (0.4, 0.4), (0.6, 0.4)),
                arc(12, 0.6, -FRAC_PI_2),
                line(13, (0.6, 0.6), (0.4, 0.6)),
                arc(14, 0.4, FRAC_PI_2),
            ],
        }],
    })
    .unwrap();
    let rod = extrude(OpKey(2), &profile, Vector3::new(0.0, 0.0, 1.0), -0.5, 0.7)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &rod,
        place: Rigid::IDENTITY,
    };
    let b = boolean(OpKey(3), BooleanOp::Subtract, &plate, &[tool])
        .unwrap()
        .0;
    let rim = edges_at(&b, 0.2)
        .into_iter()
        .filter(|&n| {
            let e = b.edges().find(|&e| b.edge(e).unwrap().name == n).unwrap();
            let ed = b.edge(e).unwrap();
            [ed.start, ed.end].iter().all(|&v| {
                let p = b.vertex(v).unwrap().point;
                p.x > 0.25 && p.x < 0.75 && p.y > 0.35 && p.y < 0.65
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(rim.len(), 4, "the rim is two lines and two half circles");
    let blends: Vec<EdgeBlend> = rim.iter().map(|&e| fillet(e, 0.02)).collect();
    let (r, _) = blend(K, &b, &blends).unwrap();
    assert_eq!(check_intersections(&r), []);
    let (area, d) = corner(0.02);
    near(
        volume(&r, 1e-5),
        0.2 - (0.04 + PI * 0.01) * 0.2 - (0.4 + 2.0 * PI * (0.1 + d)) * area,
        2e-6,
    );
}

#[test]
fn a_bosss_foot_is_filled() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Vector3;
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cyl = primitive::cylinder(OpKey(2), 1.0, 1.5, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &cyl,
        place: Rigid::translation(Vector3::new(2.0, 2.0, 0.5)),
    };
    let b = boolean(OpKey(3), BooleanOp::Unite, &plate, &[tool])
        .unwrap()
        .0;
    let foot = circles_at(&b, 1.0);
    assert_eq!(foot.len(), 1);
    let (r, _) = blend(K, &b, &[fillet(foot[0], 0.2)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let (area, d) = corner(0.2);
    // The ring the fillet adds has its centroid at radius 1 + d.
    near(
        volume(&r, 1e-5),
        16.0 + PI + 2.0 * PI * (1.0 + d) * area,
        2e-4,
    );
}

/// A slot: a stadium of length 2 and width 1 extruded 1 along `z`.
fn slot() -> Body {
    use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use std::f64::consts::FRAC_PI_2;
    let line = |key: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let arc = |key: u128, x: f64, t0: f64| {
        let f = Frame2::new(Point2::new(x, 0.5), Vector2::new(1.0, 0.0), true).unwrap();
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Circle2(Circle2::new(f, 0.5).unwrap()),
            t0,
            t1: t0 + 2.0 * FRAC_PI_2,
        }
    };
    let profile = Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, (0.0, 0.0), (2.0, 0.0)),
                arc(12, 2.0, -FRAC_PI_2),
                line(13, (2.0, 1.0), (0.0, 1.0)),
                arc(14, 0.0, FRAC_PI_2),
            ],
        }],
    };
    let profile = ValidProfile::new(profile).unwrap();
    extrude(OpKey(1), &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, 1.0)
        .unwrap()
        .0
}

/// The edges of a body with both ends at height `z`.
fn edges_at(b: &Body, z: f64) -> Vec<Name> {
    b.edges()
        .filter(|&e| {
            let ed = b.edge(e).unwrap();
            [ed.start, ed.end]
                .iter()
                .all(|&v| (b.vertex(v).unwrap().point.z - z).abs() < 1e-9)
        })
        .map(|e| b.edge(e).unwrap().name)
        .collect()
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_slots_top_all_round() {
    let b = slot();
    let top = edges_at(&b, 1.0);
    assert_eq!(top.len(), 4);
    let blends: Vec<EdgeBlend> = top.iter().map(|&e| fillet(e, 0.1)).collect();
    let (r, _) = blend(K, &b, &blends).unwrap();
    assert_eq!(check_intersections(&r), []);
    let c = r.counts();
    // Four blend faces, four rails on the top, four sections between the
    // blend faces, and the four corners where the rails meet.
    assert_eq!((c.faces, c.edges, c.vertices), (10, 20, 12));
    let (area, d) = corner(0.1);
    let want = 2.0 + PI / 4.0 - 4.0 * area - 2.0 * PI * (0.5 - d) * area;
    near(volume(&r, 1e-5), want, 2e-4);
}

#[test]
fn an_edge_split_in_two() {
    use ryukei::euler;
    let k = OpKey(1);
    let mut b = primitive::block(k, 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let n = edge(k, FaceRole::PlusX, FaceRole::PlusZ);
    let Some(ryukei::topo::EntityId::Edge(e)) = b.by_name(n) else {
        panic!()
    };
    let [t0, t1] = b.edge(e).unwrap().interval;
    let p = b
        .curve(b.edge(e).unwrap().curve)
        .unwrap()
        .point((t0 + t1) / 2.0);
    let (s, _) = euler::semv(&mut b, OpKey(5), e, (t0 + t1) / 2.0, p).unwrap();
    ryukei::pcurve::fill(&mut b).unwrap();
    let halves = [b.edge(e).unwrap().name, b.edge(s.edge).unwrap().name];
    let (r, _) = blend(K, &b, &[fillet(halves[0], 0.25), fillet(halves[1], 0.25)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let c = r.counts();
    // As for the whole edge: the halves are one rail again.
    assert_eq!((c.faces, c.edges, c.vertices), (7, 15, 10));
    let (area, _) = corner(0.25);
    near(volume(&r, 1e-5), 6.0 - area * 2.0, 1e-5);
}

/// A cylinder of radius 1 from `z = 0` to `2`, cut by a plane through
/// `(0, 0, 1.5)` tilted 0.3 rad about `x`: its top rim is an ellipse.
fn slanted() -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Vector3;
    let cyl = primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let cutter = primitive::block(OpKey(2), 6.0, 6.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let x = Vector3::new(1.0, 0.0, 0.0).normalize().unwrap();
    let place = Rigid::translation(Vector3::new(0.0, 0.0, 1.5))
        .then_after(&Rigid::rotation(x, 0.3))
        .then_after(&Rigid::translation(Vector3::new(-3.0, -3.0, 0.0)));
    let tool = Tool {
        key: ToolKey(1),
        body: &cutter,
        place,
    };
    boolean(OpKey(3), BooleanOp::Subtract, &cyl, &[tool])
        .unwrap()
        .0
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn an_oblique_rim_is_rounded_by_a_pipe() {
    use ryukei::geom::{Curve, Surface};
    let b = slanted();
    let rim = b
        .edges()
        .find(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Ellipse(_))))
        .unwrap();
    let (r, _) = blend(K, &b, &[fillet(b.edge(rim).unwrap().name, 0.2)]).unwrap();
    assert!(r.faces().any(|f| matches!(
        r.surface(r.face(f).unwrap().surface),
        Some(Surface::Pipe(_))
    )));
    let before = volume(&b, 1e-4);
    let after = volume(&r, 1e-4);
    // Between the body and the body less the corner all round (the rim is
    // a little longer than its circle).
    let (area, _) = corner(0.2);
    assert!(
        after < before && after > before - 1.1 * 2.0 * PI * area / ryukei::math::cos(0.3),
        "{before} {after}"
    );
}

/// A shaft of radius 1 along `x` and a boss of radius 0.5 standing on it.
fn shaft() -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Vector3;
    let y = Vector3::new(0.0, 1.0, 0.0).normalize().unwrap();
    let along_x = Rigid::rotation(y, std::f64::consts::FRAC_PI_2)
        .then_after(&Rigid::translation(Vector3::new(0.0, 0.0, -2.0)));
    let shaft = primitive::cylinder(OpKey(1), 1.0, 4.0, &along_x).unwrap().0;
    let boss = primitive::cylinder(OpKey(2), 0.5, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &boss,
        place: Rigid::IDENTITY,
    };
    boolean(OpKey(3), BooleanOp::Unite, &shaft, &[tool])
        .unwrap()
        .0
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_boss_on_a_shaft_is_filled_by_a_pipe() {
    use ryukei::geom::{Curve, Surface};
    let b = shaft();
    let foot = b
        .edges()
        .find(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Nurbs(_))))
        .unwrap();
    let (r, _) = blend(K, &b, &[fillet(b.edge(foot).unwrap().name, 0.1)]).unwrap();
    assert!(r.faces().any(|f| matches!(
        r.surface(r.face(f).unwrap().surface),
        Some(Surface::Pipe(_))
    )));
    let before = volume(&b, 1e-4);
    let after = volume(&r, 1e-4);
    assert!(after > before, "{before} {after}");
}

/// A plate 4 × 4 × 1 with holes of radius 0.5 through it at `centres`.
fn holes(centres: &[(f64, f64)]) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Vector3;
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools: Vec<Tool> = centres
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| Tool {
            key: ToolKey(i as u128 + 1),
            body: &rod,
            place: Rigid::translation(Vector3::new(x, y, -1.0)),
        })
        .collect();
    boolean(OpKey(3), BooleanOp::Subtract, &plate, &tools)
        .unwrap()
        .0
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn other_holes_stay_on_their_face() {
    // One rim of two: the other hole stays on the top.
    let b = holes(&[(1.0, 1.0), (3.0, 3.0)]);
    let rims = circles_at(&b, 1.0);
    assert_eq!(rims.len(), 2);
    let (area, d) = corner(0.2);
    let want = 16.0 - 2.0 * PI * 0.25 - 2.0 * PI * (0.5 + d) * area;
    for rim in rims {
        let (r, _) = blend(K, &b, &[fillet(rim, 0.2)]).unwrap();
        assert_eq!(check_intersections(&r), []);
        near(volume(&r, 1e-5), want, 2e-4);
    }
    // Each edge of the plate's top beside a hole: the hole stays on the
    // top, whichever face the blend's new rail goes on.
    let b = holes(&[(2.0, 2.0)]);
    let (area, _) = corner(0.25);
    for side in [
        FaceRole::PlusX,
        FaceRole::MinusX,
        FaceRole::PlusY,
        FaceRole::MinusY,
    ] {
        let e = edge(OpKey(1), side, FaceRole::PlusZ);
        let (r, _) = blend(K, &b, &[fillet(e, 0.25)]).unwrap();
        assert_eq!(check_intersections(&r), []);
        near(volume(&r, 1e-5), 16.0 - PI * 0.25 - 4.0 * area, 1e-4);
    }
}

fn refused(r: Result<(Body, ryukei::name::Journal), ryukei::Error>) -> ryukei::BlendError {
    match r {
        Err(ryukei::Error::InvalidBlend(e)) => e,
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("blended"),
    }
}

#[test]
fn blends_that_run_off_their_faces_are_refused() {
    use ryukei::BlendError;
    let k = OpKey(1);
    let b = primitive::block(k, 1.0, 1.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let px = edge(k, FaceRole::PlusX, FaceRole::PlusZ);
    let mx = edge(k, FaceRole::MinusX, FaceRole::PlusZ);
    // A radius past the faces: the rail misses the edge it should end on.
    let err = refused(blend(K, &b, &[fillet(px, 1.2)]));
    assert!(
        matches!(err, BlendError::Overflow { edge, .. } if edge == px),
        "{err:?}"
    );
    // Both edges of the top, their strips overlapping in the middle.
    let err = refused(blend(K, &b, &[fillet(px, 0.6), fillet(mx, 0.6)]));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
    assert!(blend(K, &b, &[fillet(px, 0.4), fillet(mx, 0.4)]).is_ok());
    // A hole whose rim the rail would cross.
    let p = holes_of(&[(3.5, 2.0, 0.3)]);
    let e = edge(OpKey(1), FaceRole::PlusX, FaceRole::PlusZ);
    let err = refused(blend(K, &p, &[fillet(e, 0.6)]));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
    // A hole inside the strip the fillet takes.
    let p = holes_of(&[(3.88, 2.0, 0.05)]);
    let err = refused(blend(K, &p, &[fillet(e, 0.25)]));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
    assert!(blend(K, &p, &[fillet(e, 0.06)]).is_ok());
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_tubes_rims_meet_on_its_top() {
    use ryukei::BlendError;
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let outer = primitive::cylinder(OpKey(1), 1.2, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let inner = primitive::cylinder(OpKey(2), 1.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tool = Tool {
        key: ToolKey(1),
        body: &inner,
        place: Rigid::translation(ryukei::geom::Vector3::new(0.0, 0.0, -1.0)),
    };
    let tube = boolean(OpKey(3), BooleanOp::Subtract, &outer, &[tool])
        .unwrap()
        .0;
    let rims = circles_at(&tube, 1.0);
    assert_eq!(rims.len(), 2);
    let err = refused(blend(
        K,
        &tube,
        &[fillet(rims[0], 0.15), fillet(rims[1], 0.15)],
    ));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
    let (r, _) = blend(K, &tube, &[fillet(rims[0], 0.05), fillet(rims[1], 0.05)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let (area, d) = corner(0.05);
    let want = PI * (1.44 - 1.0) - 2.0 * PI * (1.2 - d) * area - 2.0 * PI * (1.0 + d) * area;
    near(volume(&r, 1e-5), want, 2e-4);
}

/// A plate 4 × 4 × 1 with holes `(x, y, radius)` through it.
fn holes_of(spec: &[(f64, f64, f64)]) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::Vector3;
    let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rods: Vec<Body> = spec
        .iter()
        .map(|&(_, _, r)| {
            primitive::cylinder(OpKey(2), r, 3.0, &Rigid::IDENTITY)
                .unwrap()
                .0
        })
        .collect();
    let tools: Vec<Tool> = spec
        .iter()
        .zip(&rods)
        .enumerate()
        .map(|(i, (&(x, y, _), rod))| Tool {
            key: ToolKey(i as u128 + 1),
            body: rod,
            place: Rigid::translation(Vector3::new(x, y, -1.0)),
        })
        .collect();
    boolean(OpKey(3), BooleanOp::Subtract, &plate, &tools)
        .unwrap()
        .0
}

/// Faults of the self-intersection check.
fn faults_but_pipe_rails(b: &Body) -> Vec<ryukei::check::Fault> {
    check_intersections(b)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_chain_across_an_earlier_fillets_end() {
    use ryukei::blend::tangent_chain;
    use ryukei::geom::Curve;
    let k = OpKey(1);
    let b = primitive::block(k, 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let (r, _) = blend(
        K,
        &b,
        &[fillet(edge(k, FaceRole::PlusX, FaceRole::PlusZ), 0.25)],
    )
    .unwrap();
    // The fillet's end arc on -Y runs on tangentially into the edges of
    // that face either side: a chain of three, joined at the fillet's
    // rails.
    let arc = r
        .edges()
        .find(|&e| {
            matches!(r.curve(r.edge(e).unwrap().curve), Some(Curve::Circle(c)) if c.frame().origin().y.abs() < 1e-9)
        })
        .unwrap();
    let chain = tangent_chain(&r, arc).unwrap();
    assert_eq!(chain.len(), 3);
    let blends: Vec<EdgeBlend> = chain
        .iter()
        .map(|&e| fillet(r.edge(e).unwrap().name, 0.1))
        .collect();
    let (s, _) = blend(OpKey(0xb2), &r, &blends).unwrap();
    assert_eq!(faults_but_pipe_rails(&s), []);
    // A fillet round a cylinder's end, between two straight ones.
    assert!(volume(&s, 1e-4) < volume(&r, 1e-4));
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_chain_round_a_pipe_fillets_end() {
    use ryukei::blend::tangent_chain;
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Curve, Surface, Vector3};
    // Half the oblique rim: the plane x = 0 cuts it square at its ends.
    let half = primitive::block(
        OpKey(4),
        3.0,
        6.0,
        6.0,
        &Rigid::translation(Vector3::new(-3.0, -3.0, -1.0)),
    )
    .unwrap()
    .0;
    let tool = Tool {
        key: ToolKey(9),
        body: &half,
        place: Rigid::IDENTITY,
    };
    let b = boolean(OpKey(5), BooleanOp::Subtract, &slanted(), &[tool])
        .unwrap()
        .0;
    let arc = b
        .edges()
        .find(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Ellipse(_))))
        .unwrap();
    let (r, _) = blend(K, &b, &[fillet(b.edge(arc).unwrap().name, 0.2)]).unwrap();
    let pipe = r
        .faces()
        .find(|&f| {
            matches!(
                r.surface(r.face(f).unwrap().surface),
                Some(Surface::Pipe(_))
            )
        })
        .unwrap();
    // An end curve of the pipe fillet, fitted, runs on tangentially into
    // the cut face's edges: the chain round that face's top.
    let end = r
        .face_loops(pipe)
        .flat_map(|l| r.loop_fins(l).collect::<Vec<_>>())
        .map(|f| r.fin(f).unwrap().edge)
        .find(|&e| tangent_chain(&r, e).unwrap().len() > 1)
        .unwrap();
    let chain = tangent_chain(&r, end).unwrap();
    assert_eq!(chain.len(), 5);
    let blends: Vec<EdgeBlend> = chain
        .iter()
        .map(|&e| fillet(r.edge(e).unwrap().name, 0.05))
        .collect();
    let (s, _) = blend(OpKey(0xb2), &r, &blends).unwrap();
    // A blend face on a pipe beside the earlier one.
    let pipes = s
        .faces()
        .filter(|&f| {
            matches!(
                s.surface(s.face(f).unwrap().surface),
                Some(Surface::Pipe(_))
            )
        })
        .count();
    assert!(pipes >= 2);
    assert!(volume(&s, 1e-4) < volume(&r, 1e-4));
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_chain_round_a_pipe_fillets_end_cut_off_square() {
    use ryukei::blend::tangent_chain;
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Curve, Surface, Vector3};
    // The oblique rim less the part of it with x < 0.3: the plane cuts it
    // off square to neither its rim nor its fillet.
    let half = primitive::block(
        OpKey(4),
        3.0,
        6.0,
        6.0,
        &Rigid::translation(Vector3::new(-2.7, -3.0, -1.0)),
    )
    .unwrap()
    .0;
    let tool = Tool {
        key: ToolKey(9),
        body: &half,
        place: Rigid::IDENTITY,
    };
    let b = boolean(OpKey(5), BooleanOp::Subtract, &slanted(), &[tool])
        .unwrap()
        .0;
    let arc = b
        .edges()
        .find(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Ellipse(_))))
        .unwrap();
    let (r, _) = blend(K, &b, &[fillet(b.edge(arc).unwrap().name, 0.2)]).unwrap();
    assert_eq!(check_intersections(&r), []);
    let pipe = r
        .faces()
        .find(|&f| {
            matches!(
                r.surface(r.face(f).unwrap().surface),
                Some(Surface::Pipe(_))
            )
        })
        .unwrap();
    // The chain round the cut face's top: its sides, the fillet's end
    // curves and the edge along the oblique top between them.
    let end = r
        .face_loops(pipe)
        .flat_map(|l| r.loop_fins(l).collect::<Vec<_>>())
        .map(|f| r.fin(f).unwrap().edge)
        .find(|&e| tangent_chain(&r, e).unwrap().len() > 1)
        .unwrap();
    let chain = tangent_chain(&r, end).unwrap();
    assert_eq!(chain.len(), 5);
    let blends: Vec<EdgeBlend> = chain
        .iter()
        .map(|&e| fillet(r.edge(e).unwrap().name, 0.05))
        .collect();
    let (s, _) = blend(OpKey(0xb2), &r, &blends).unwrap();
    assert_eq!(faults_but_pipe_rails(&s), []);
    assert!(volume(&s, 1e-4) < volume(&r, 1e-4));
}
// Capped ends (#1758): a concave fillet ending at a free end, where its
// rail on the face it rolls on runs past the end face's footprint. The
// end face is carried on to cut it off. Sizes are in millimetres.

const MM: f64 = 1e-3;

/// A block of size `s` placed with its least corner at `at` (mm).
fn mm_block(key: u128, s: [f64; 3], at: [f64; 3]) -> (Body, Rigid) {
    let b = primitive::block(
        OpKey(key),
        s[0] * MM,
        s[1] * MM,
        s[2] * MM,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let at = ryukei::geom::Vector3::new(at[0] * MM, at[1] * MM, at[2] * MM);
    (b, Rigid::translation(at))
}

/// `base` with every body of `tools` united to it.
fn united(base: Body, tools: &[(Body, Rigid)]) -> Body {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let tools: Vec<Tool> = tools
        .iter()
        .enumerate()
        .map(|(i, (body, place))| Tool {
            key: ToolKey(i as u128 + 1),
            body,
            place: *place,
        })
        .collect();
    boolean(OpKey(99), BooleanOp::Unite, &base, &tools)
        .unwrap()
        .0
}

/// The plate of #1758: 60 × 40 × 5 mm.
fn mm_plate() -> Body {
    primitive::block(OpKey(1), 60.0 * MM, 40.0 * MM, 5.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0
}

/// The names of the line edges whose two ends (in mm) pass `f`.
fn edges_where(b: &Body, f: impl Fn([f64; 3], [f64; 3]) -> bool) -> Vec<Name> {
    let mm = |p: ryukei::geom::Point3| [p.x / MM, p.y / MM, p.z / MM];
    b.edges()
        .filter(|&e| {
            let ed = b.edge(e).unwrap();
            let p = b.vertex(ed.start).unwrap().point;
            let q = b.vertex(ed.end).unwrap().point;
            f(mm(p), mm(q))
        })
        .map(|e| b.edge(e).unwrap().name)
        .collect()
}

fn at(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn mm_fillet(edge: Name, r: f64) -> EdgeBlend {
    fillet(edge, r * MM)
}

/// The blended body, checked clean, and its volume in mm³.
fn capped(b: &Body, blends: &[EdgeBlend]) -> f64 {
    let (r, _) = blend(K, b, blends).unwrap();
    assert_eq!(check_intersections(&r), []);
    volume(&r, 1e-6) / (MM * MM * MM)
}

/// How far a mesh at `capped`'s chord (1 µm) may miss a fillet's volume
/// in mm³: the chord along its arc, along `len`.
fn chord_bound(r: f64, len: f64) -> f64 {
    1e-3 * PI / 2.0 * r * len
}

/// A fillet's swept volume in mm³: radius `r` along `len` of a square
/// edge, its ends cut off square.
fn swept(r: f64, len: f64) -> f64 {
    (1.0 - PI / 4.0) * r * r * len
}

/// The issue's own case, with SOLIDWORKS's volume: a 30 × 6 × 10 mm rib
/// in the middle of the plate, R2 on one long root edge, 13825.752 mm³.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_ribs_free_ends_are_capped() {
    use ryukei::blend::Chamfer;
    let b = united(
        mm_plate(),
        &[mm_block(2, [30.0, 6.0, 10.0], [15.0, 17.0, 5.0])],
    );
    let root = |y: f64| {
        edges_where(&b, |p, q| {
            at(p[1], y) && at(q[1], y) && at(p[2], 5.0) && at(q[2], 5.0)
        })
    };
    let (front, back) = (root(17.0), root(23.0));
    assert_eq!((front.len(), back.len()), (1, 1));
    let base = 60.0 * 40.0 * 5.0 + 30.0 * 6.0 * 10.0;
    for r in [2.0, 0.5] {
        near(
            capped(&b, &[mm_fillet(front[0], r)]),
            base + swept(r, 30.0),
            chord_bound(r, 30.0),
        );
    }
    near(capped(&b, &[mm_fillet(front[0], 2.0)]), 13825.752, 0.02);
    // Both long root edges.
    let both = [mm_fillet(front[0], 2.0), mm_fillet(back[0], 2.0)];
    near(
        capped(&b, &both),
        base + 2.0 * swept(2.0, 30.0),
        2.0 * chord_bound(2.0, 30.0),
    );
    // A concave chamfer fills a triangle, flat faces only: exact.
    let chamfer = EdgeBlend {
        edge: front[0],
        kind: BlendKind::Chamfer(Chamfer::Equal { distance: 2.0 * MM }),
    };
    near(capped(&b, &[chamfer]), base + 0.5 * 2.0 * 2.0 * 30.0, 1e-6);
}

/// The issue's three boxes (a foot, a wall and a rib between them) and
/// its two twins: no wall, and a 2 mm gap between the rib and the wall.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_gussets_free_end_is_capped() {
    let foot = || {
        let place = Rigid::translation(ryukei::geom::Vector3::new(0.0, 0.0, -30.0 * MM));
        primitive::block(OpKey(1), 36.0 * MM, 8.0 * MM, 60.0 * MM, &place)
            .unwrap()
            .0
    };
    let wall = || mm_block(2, [6.0, 30.0, 60.0], [0.0, 0.0, -30.0]);
    let three = united(
        foot(),
        &[wall(), mm_block(3, [24.0, 18.0, 8.0], [6.0, 8.0, -4.0])],
    );
    let nowall = united(foot(), &[mm_block(3, [24.0, 18.0, 8.0], [6.0, 8.0, -4.0])]);
    let gap = united(
        foot(),
        &[wall(), mm_block(3, [22.0, 18.0, 8.0], [8.0, 8.0, -4.0])],
    );
    let feet = 36.0 * 8.0 * 60.0 + 6.0 * 22.0 * 60.0;
    for (b, len, base) in [
        (&three, 24.0, feet + 24.0 * 18.0 * 8.0),
        (&nowall, 24.0, 36.0 * 8.0 * 60.0 + 24.0 * 18.0 * 8.0),
        (&gap, 22.0, feet + 22.0 * 18.0 * 8.0),
    ] {
        let e = edges_where(b, |p, q| {
            at(p[1], 8.0) && at(q[1], 8.0) && at(p[2], -4.0) && at(q[2], -4.0)
        });
        assert_eq!(e.len(), 1);
        for r in [0.5, 2.0] {
            near(
                capped(b, &[mm_fillet(e[0], r)]),
                base + swept(r, len),
                chord_bound(r, len),
            );
        }
    }
}

/// A rib whose footprint is a triangle with its point mid-plate: the
/// root edge's end face meets it at about 11°, so the end face carried on
/// cuts the fillet off obliquely, and the fillet runs on past the point.
/// Where an end plane leaves the edge's square by `k` (mm along the edge
/// per mm across it), the fillet gains `k` times its first moment about
/// the edge, `r³ (10 − 3π) / 12`.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_pointed_ribs_end_is_capped_obliquely() {
    use ryukei::geom::{Curve2, Frame, Line2, Point2, Point3, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let line = |key: u128, a: (f64, f64), b: (f64, f64)| {
        let (a, b) = (
            Point2::new(a.0 * MM, a.1 * MM),
            Point2::new(b.0 * MM, b.1 * MM),
        );
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Line2(Line2::through(a, b).unwrap()),
            t0: 0.0,
            t1: a.distance(b),
        }
    };
    let frame = Frame::new(
        Point3::new(0.0, 0.0, 5.0 * MM),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let profile = Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, (15.0, 17.0), (45.0, 20.0)),
                line(12, (45.0, 20.0), (15.0, 23.0)),
                line(13, (15.0, 23.0), (15.0, 17.0)),
            ],
        }],
    };
    let rib = extrude(
        OpKey(5),
        &ValidProfile::new(profile).unwrap(),
        Vector3::new(0.0, 0.0, 1.0),
        0.0,
        10.0 * MM,
    )
    .unwrap()
    .0;
    let b = united(mm_plate(), &[(rib, Rigid::IDENTITY)]);
    let e = edges_where(&b, |p, q| {
        let ends = [p[1], q[1]];
        at(p[2], 5.0)
            && at(q[2], 5.0)
            && ends.iter().any(|&y| at(y, 17.0))
            && ends.iter().any(|&y| at(y, 20.0))
    });
    assert_eq!(e.len(), 1);
    // The root edge's length, and the end planes' slants: the base's
    // (x = 15) leans 0.1 back, the point's (towards (15, 23)) 4.95 on.
    let len = (30.0f64 * 30.0 + 3.0 * 3.0).sqrt();
    let slant = 4.95 + 0.1;
    for r in [2.0, 0.5] {
        let moment = r * r * r * (10.0 - 3.0 * PI) / 12.0;
        let want = 12000.0 + 900.0 + swept(r, len) + slant * moment;
        near(capped(&b, &[mm_fillet(e[0], r)]), want, chord_bound(r, len));
    }
}

/// A triangular gusset on an L bracket: the plate, an upright 5 mm thick
/// along its left edge, and between them a 6 mm thick triangle in the
/// plane y = 17 with legs `a` along the plate and `b` up the upright (in
/// mm), and its six concave edges: along the plate, up the upright, and
/// across at each tip.
struct Gusset {
    body: Body,
    foot: Vec<Name>,
    up: Vec<Name>,
    foot_tip: Vec<Name>,
    up_tip: Vec<Name>,
    /// Its volume in mm³, and its legs.
    base: f64,
    legs: [f64; 2],
}

fn gusset(a: f64, b: f64) -> Gusset {
    use ryukei::geom::{Curve2, Frame, Line2, Point2, Point3, Vector3};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let line = |key: u128, p: (f64, f64), q: (f64, f64)| {
        let (p, q) = (
            Point2::new(p.0 * MM, p.1 * MM),
            Point2::new(q.0 * MM, q.1 * MM),
        );
        Segment {
            key: SegmentKey(key),
            curve: Curve2::Line2(Line2::through(p, q).unwrap()),
            t0: 0.0,
            t1: p.distance(q),
        }
    };
    // The gusset's triangle in the plane y = 17: x across, z up.
    let frame = Frame::new(
        Point3::new(0.0, 17.0 * MM, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let (x, z) = (5.0 + a, 5.0 + b);
    let profile = Profile {
        frame,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![
                line(11, (5.0, 5.0), (x, 5.0)),
                line(12, (x, 5.0), (5.0, z)),
                line(13, (5.0, z), (5.0, 5.0)),
            ],
        }],
    };
    let rib = extrude(
        OpKey(5),
        &ValidProfile::new(profile).unwrap(),
        Vector3::new(0.0, 1.0, 0.0),
        0.0,
        6.0 * MM,
    )
    .unwrap()
    .0;
    let upright = mm_block(2, [5.0, 40.0, 55.0], [0.0, 0.0, 5.0]);
    let body = united(mm_plate(), &[upright, (rib, Rigid::IDENTITY)]);
    let side = |y: f64| (17.0 - 1e-6..=23.0 + 1e-6).contains(&y);
    let edge_at = |n: usize, f: &dyn Fn([f64; 3], [f64; 3]) -> bool| {
        let e = edges_where(&body, |p, q| side(p[1]) && side(q[1]) && f(p, q));
        assert_eq!(e.len(), n);
        e
    };
    // Along x on the plate, along z on the upright, across y at the tips.
    let foot = edge_at(2, &|p, q| {
        at(p[2], 5.0) && at(q[2], 5.0) && at(p[1], q[1]) && (p[0] - q[0]).abs() > 1.0
    });
    let up = edge_at(2, &|p, q| {
        at(p[0], 5.0) && at(q[0], 5.0) && at(p[1], q[1]) && (p[2] - q[2]).abs() > 1.0
    });
    let foot_tip = edge_at(1, &|p, q| {
        at(p[2], 5.0) && at(q[2], 5.0) && at(p[0], x) && at(q[0], x)
    });
    let up_tip = edge_at(1, &|p, q| {
        at(p[0], 5.0) && at(q[0], 5.0) && at(p[2], z) && at(q[2], z)
    });
    Gusset {
        body,
        foot,
        up,
        foot_tip,
        up_tip,
        base: 12000.0 + 5.0 * 40.0 * 55.0 + 0.5 * a * b * 6.0,
        legs: [a, b],
    }
}

/// A concave fillet's first moment about its edge, in mm⁴: where an end
/// plane leaves the edge's square by `k` (mm along per mm across), the
/// fillet gains `k` times it.
fn moment(r: f64) -> f64 {
    r * r * r * (10.0 - 3.0 * PI) / 12.0
}

/// A tip fillet's section, in mm²: radius `r` in a concave edge whose
/// faces turn by `a` (the gusset's slope against the face it stands on).
fn tip_section(r: f64, a: f64) -> f64 {
    r * r * (ryukei::math::tan(a / 2.0) - a / 2.0)
}

/// What a capped trim at a gusset's tip adds, in mm³, beyond the two
/// fillets each capped alone: the long fillet (radius `rl`) cut off by
/// the sloped face carried on, the tip fillet (radius `rt`, the slope at
/// `a`) cut off square by the gusset's side carried on, and between them
/// what lies in both fillets' sections beside the gusset and past the
/// slope (#1816). At height `h` over the face the tip stands on, that is
/// the tip fillet's section's width there (from the slope to its arc)
/// times the long fillet's (from its arc to the gusset's side),
/// integrated up to where the tip fillet's arc meets the slope or the
/// long fillet's section ends, whichever is lower; Simpson's rule over
/// 20,000 steps puts it within 1e-12 mm³.
fn tip_overlap(rl: f64, rt: f64, a: f64) -> f64 {
    use ryukei::math::{sqrt, tan};
    let l = rt * tan(a / 2.0);
    let top = (l * ryukei::math::sin(a)).min(rl);
    let f = |h: f64| {
        let across = l - sqrt((rt * rt - (rt - h) * (rt - h)).max(0.0)) + h / tan(a);
        let beside = rl - sqrt((rl * rl - (h - rl) * (h - rl)).max(0.0));
        across * beside
    };
    let n = 20_000;
    let step = top / n as f64;
    let mut sum = f(0.0) + f(top);
    for i in 1..n {
        sum += f(i as f64 * step) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * step / 3.0
}

/// Two equal concave fillets of radius `r` meeting square in an inside
/// corner overlap by `r³ (5/3 − π/2)` mm³: at a distance `s` across both,
/// each leaves `r − √(r² − s²)` of the other's square.
fn corner_overlap(r: f64) -> f64 {
    r * r * r * (5.0 / 3.0 - PI / 2.0)
}

/// A gusset's closed loop in mm³: the long edges at `r`, the tips at
/// `rt`. Each long fillet is capped by the slope carried on, each tip
/// fillet square by the sides; the long fillets overlap in the upright's
/// two inside corners, and each of the four tips adds its capped trim.
fn loop_volume(g: &Gusset, r: f64, rt: f64) -> f64 {
    let [a, b] = g.legs;
    let (a_foot, a_up) = (ryukei::math::atan2(b, a), ryukei::math::atan2(a, b));
    g.base + 2.0 * (swept(r, a) - a / b * moment(r)) + 2.0 * (swept(r, b) - b / a * moment(r))
        - 2.0 * corner_overlap(r)
        + 6.0 * (tip_section(rt, a_foot) + tip_section(rt, a_up))
        + 2.0 * (tip_overlap(r, rt, a_foot) + tip_overlap(r, rt, a_up))
}

/// How far a mesh at `capped`'s chord may miss a gusset loop's volume:
/// its six fillets' chord bounds.
fn loop_bound(g: &Gusset, r: f64, rt: f64) -> f64 {
    let [a, b] = g.legs;
    2.0 * (chord_bound(r, a) + chord_bound(r, b) + chord_bound(rt, 6.0))
}

/// The issue's real part: a triangular gusset (40 × 35 mm, 6 mm thick)
/// on an L bracket. Each of its six concave edges alone builds, capped
/// where it meets the sloped face; the closed loop of all six, where the
/// tip edges meet the long ones at about 41° and 49°, needs capped trims
/// (#1816): each tip fillet's rail on the slope runs on past the
/// gusset's side, onto the slope carried on, where the slope cuts the
/// long fillet off.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_triangular_gussets_edges_are_capped() {
    let g = gusset(40.0, 35.0);
    let b = &g.body;
    // A long edge ends on the upright (or the plate) square, and on the
    // sloped face carried on, which leans 8/7 (or 7/8) back with height.
    for r in [2.0, 0.5] {
        for e in &g.foot {
            let want = g.base + swept(r, 40.0) - 8.0 / 7.0 * moment(r);
            near(capped(b, &[mm_fillet(*e, r)]), want, chord_bound(r, 40.0));
        }
        for e in &g.up {
            let want = g.base + swept(r, 35.0) - 7.0 / 8.0 * moment(r);
            near(capped(b, &[mm_fillet(*e, r)]), want, chord_bound(r, 35.0));
        }
    }
    // A tip edge turns by the slope, about 41.2° on the plate and 48.8°
    // on the upright: its fillet's section is r² (tan(α/2) − α/2), cut
    // off square by the gusset's sides carried on.
    let (a_foot, a_up) = (
        ryukei::math::atan2(35.0, 40.0),
        ryukei::math::atan2(40.0, 35.0),
    );
    for r in [2.0, 0.5] {
        for (edges, a) in [(&g.foot_tip, a_foot), (&g.up_tip, a_up)] {
            for e in edges {
                near(
                    capped(b, &[mm_fillet(*e, r)]),
                    g.base + 6.0 * tip_section(r, a),
                    chord_bound(r, 6.0),
                );
            }
        }
    }
    // The four long edges together: they trim each other at the upright.
    let longs: Vec<EdgeBlend> = g
        .foot
        .iter()
        .chain(&g.up)
        .map(|&e| mm_fillet(e, 2.0))
        .collect();
    let r = 2.0;
    near(
        capped(b, &longs),
        g.base
            + 2.0 * (swept(r, 40.0) - 8.0 / 7.0 * moment(r))
            + 2.0 * (swept(r, 35.0) - 7.0 / 8.0 * moment(r))
            - 2.0 * corner_overlap(r),
        2.0 * (chord_bound(r, 40.0) + chord_bound(r, 35.0)),
    );
    // The closed loop, at 2 mm and at 2 mm with 0.5 mm tips.
    let tips: Vec<Name> = g.foot_tip.iter().chain(&g.up_tip).copied().collect();
    for tip_r in [2.0, 0.5] {
        let all: Vec<EdgeBlend> = longs
            .iter()
            .cloned()
            .chain(tips.iter().map(|&e| mm_fillet(e, tip_r)))
            .collect();
        near(
            capped(b, &all),
            loop_volume(&g, r, tip_r),
            loop_bound(&g, r, tip_r),
        );
    }
}
/// #1885: each side of the gusset is one sharp edge that both of its
/// capped trims split; after the loop that edge's name is on exactly one
/// edge of the result. And the loop at tips larger than the long fillets
/// (0.5/2, 1/2, 1/1.5 and 2/2.5 mm), with the 2/2 and 2/0.5 mm cases,
/// encloses [`loop_volume`].
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_gussets_loop_keeps_each_sharp_edge_once_and_takes_larger_tips() {
    let g = gusset(40.0, 35.0);
    let b = &g.body;
    // The slope's edges on the gusset's two sides, y = 17 and y = 23,
    // from (45, y, 5) to (5, y, 40).
    let sharp = edges_where(b, |p, q| {
        let side = |y: f64| at(y, 17.0) || at(y, 23.0);
        let ends = |p: [f64; 3], q: [f64; 3]| {
            at(p[0], 45.0) && at(p[2], 5.0) && at(q[0], 5.0) && at(q[2], 40.0)
        };
        side(p[1]) && at(p[1], q[1]) && (ends(p, q) || ends(q, p))
    });
    assert_eq!(sharp.len(), 2, "{sharp:?}");
    let tips: Vec<Name> = g.foot_tip.iter().chain(&g.up_tip).copied().collect();
    for (r, rt) in [
        (2.0, 2.0),
        (2.0, 0.5),
        (0.5, 2.0),
        (1.0, 2.0),
        (1.0, 1.5),
        (2.0, 2.5),
    ] {
        let all: Vec<EdgeBlend> = g
            .foot
            .iter()
            .chain(&g.up)
            .map(|&e| mm_fillet(e, r))
            .chain(tips.iter().map(|&e| mm_fillet(e, rt)))
            .collect();
        let (out, _) = blend(K, b, &all).unwrap();
        assert_eq!(check_intersections(&out), [], "r {r} rt {rt}");
        for &n in &sharp {
            let on = out
                .edges()
                .filter(|&e| out.edge(e).unwrap().name == n)
                .count();
            assert_eq!(on, 1, "r {r} rt {rt}: {n:?} on {on} edges");
        }
        near(
            volume(&out, 1e-6) / (MM * MM * MM),
            loop_volume(&g, r, rt),
            loop_bound(&g, r, rt),
        );
    }
}

/// Seeded gussets (#1816): legs `40 cos α` and `40 sin α` mm for a tip
/// angle α from 20° to 70°, the long edges at 0.5 to 2 mm and the tips at
/// 0.25 to 2.5 mm. Every closed loop builds, checks clean and encloses
/// [`loop_volume`], or is refused `Uncertain` where the two fillets'
/// intersection, which touches the face they share where their rails
/// cross, can't be certified: v0.12.3's trims refuse those alike (5 of
/// the first 96 seeds, the rest `Overflow` there; #1882), and they
/// stay rare.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn seeded_gussets_close_their_loops() {
    use ryukei::{BlendError, Error};
    let mut rng = ryukei_testkit::Lcg::new(0x6775_7373_6574);
    let mut uncertain = 0;
    for case in 0..24 {
        let alpha = rng.next_f64(20.0, 70.0) * PI / 180.0;
        let (a, b) = (
            40.0 * ryukei::math::cos(alpha),
            40.0 * ryukei::math::sin(alpha),
        );
        let r = rng.next_f64(0.5, 2.0);
        let rt = rng.next_f64(0.25, 2.5);
        let g = gusset(a, b);
        let all: Vec<EdgeBlend> = g
            .foot
            .iter()
            .chain(&g.up)
            .map(|&e| mm_fillet(e, r))
            .chain(
                g.foot_tip
                    .iter()
                    .chain(&g.up_tip)
                    .map(|&e| mm_fillet(e, rt)),
            )
            .collect();
        let what = format!(
            "case {case}: α {:.2}°, r {r:.3}, tips {rt:.3}",
            alpha * 180.0 / PI
        );
        match blend(K, &g.body, &all) {
            Ok((x, _)) => {
                assert_eq!(check_intersections(&x), [], "{what}");
                let got = volume(&x, 1e-6) / (MM * MM * MM);
                let want = loop_volume(&g, r, rt);
                assert!(
                    (got - want).abs() <= loop_bound(&g, r, rt),
                    "{what}: {got} against {want}"
                );
            }
            Err(Error::InvalidBlend(BlendError::Uncertain { .. })) => uncertain += 1,
            Err(e) => panic!("{what}: {e:?}"),
        }
    }
    assert!(uncertain <= 2, "{uncertain} of 24 uncertain");
}

/// A capped trim's carried-on stretch crosses nothing: a 1 × 0.6 ×
/// 0.4 mm block on the plate under it, beside the gusset's foot tip, lies
/// in the long fillet's strip there and is refused.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_block_under_a_capped_trim_is_refused() {
    use ryukei::BlendError;
    let g = gusset(40.0, 35.0);
    let b = united(g.body, &[mm_block(9, [1.0, 0.6, 0.4], [43.0, 16.1, 5.0])]);
    let all: Vec<EdgeBlend> = g
        .foot
        .iter()
        .chain(&g.up)
        .chain(&g.foot_tip)
        .chain(&g.up_tip)
        .map(|&e| mm_fillet(e, 2.0))
        .collect();
    let err = refused(blend(K, &b, &all));
    assert!(matches!(err, BlendError::Overflow { .. }), "{err:?}");
}

/// The end face carried on may not cross another face: a block on the
/// plate across the carried-on cut is refused, one just past it builds.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn a_capped_end_crossing_a_face_is_refused() {
    use ryukei::BlendError;
    let rib = || mm_block(2, [30.0, 6.0, 10.0], [15.0, 17.0, 5.0]);
    let root = |b: &Body| {
        edges_where(b, |p, q| {
            at(p[1], 17.0)
                && at(q[1], 17.0)
                && at(p[2], 5.0)
                && at(q[2], 5.0)
                && p[0] > 14.0
                && q[0] > 14.0
        })
    };
    // The cut at x = 45 is carried on from y = 17 to y = 15.
    let on = united(
        mm_plate(),
        &[rib(), mm_block(3, [0.8, 1.0, 1.0], [44.8, 15.5, 5.0])],
    );
    let e = root(&on);
    assert_eq!(e.len(), 1);
    let err = refused(blend(K, &on, &[mm_fillet(e[0], 2.0)]));
    assert!(
        matches!(err, BlendError::Overflow { edge, .. } if edge == e[0]),
        "{err:?}"
    );
    let past = united(
        mm_plate(),
        &[rib(), mm_block(3, [0.8, 1.0, 1.0], [45.2, 15.5, 5.0])],
    );
    let e = root(&past);
    assert_eq!(e.len(), 1);
    let want = 12000.0 + 1800.0 + 0.8 + swept(2.0, 30.0);
    near(
        capped(&past, &[mm_fillet(e[0], 2.0)]),
        want,
        chord_bound(2.0, 30.0),
    );
}
