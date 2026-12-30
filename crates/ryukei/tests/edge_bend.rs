//! Which way edges bend, against how much of a small circle round each
//! lies inside the body: less than half of it at a convex edge, more at a
//! concave one, half where the faces run on into each other.

use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Curve2, Frame, Line2, Point2, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::measure::{BendRefusal, EdgeBend, edge_bend};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::sweep::{LoftOptions, Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, loft};
use ryukei::topo::{Body, EdgeId};
use std::collections::BTreeMap;

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn apply(op: BooleanOp, target: &Body, tool: &Body, place: Rigid) -> Body {
    let tool = Tool {
        key: ToolKey(1),
        body: tool,
        place,
    };
    boolean(OpKey(9), op, target, &[tool]).unwrap().0
}

/// How much of a circle of radius `r` round the edge, a fraction `k` along
/// it, is inside.
fn inside(b: &Body, e: EdgeId, k: f64, r: f64) -> f64 {
    let edge = b.edge(e).unwrap();
    let c = b.curve(edge.curve).unwrap();
    let [t0, t1] = edge.interval;
    let t = t0 + (t1 - t0) * k;
    let (p, u) = (c.point(t), c.tangent(t).unwrap().get());
    let x = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ]
    .into_iter()
    .map(|a| a.cross(u))
    .max_by(|a, b| a.length().total_cmp(&b.length()))
    .unwrap()
    .normalize()
    .unwrap()
    .get();
    let y = u.cross(x);
    const N: usize = 72;
    let n = (0..N)
        .filter(|i| {
            let (sin, cos) =
                ryukei::math::sin_cos((*i as f64 + 0.37) * std::f64::consts::TAU / N as f64);
            matches!(
                point_in_body(b, p + (x * cos + y * sin) * r),
                Ok(Inclusion::Inside)
            )
        })
        .count();
    n as f64 / N as f64
}

/// Every edge of `b` against the circles round it; how many of each there
/// are.
fn count(b: &Body, r: f64) -> BTreeMap<&'static str, usize> {
    let mut out = BTreeMap::new();
    for e in b.edges() {
        let parts = [0.21, 0.5, 0.83].map(|k| inside(b, e, k, r));
        let (what, ok) = match edge_bend(b, e) {
            Ok(EdgeBend::Convex) => ("convex", parts.iter().all(|x| *x < 0.49)),
            Ok(EdgeBend::Concave) => ("concave", parts.iter().all(|x| *x > 0.51)),
            Ok(EdgeBend::Smooth) => ("smooth", parts.iter().all(|x| (x - 0.5).abs() < 0.06)),
            Err(e) => panic!("{e:?}"),
        };
        assert!(ok, "{what}: {parts:?}");
        *out.entry(what).or_default() += 1;
    }
    out
}

#[test]
fn a_pocket_with_rounded_corners_has_every_kind() {
    let k = OpKey(1);
    let block = primitive::block(k, 4.0, 4.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    assert_eq!(count(&block, 0.01), [("convex", 12)].into());
    let tool = primitive::block(OpKey(2), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let pocket = apply(BooleanOp::Subtract, &block, &tool, at(1.0, 1.0, 1.0));
    // The rim's four are convex; four uprights and four round the floor.
    assert_eq!(
        count(&pocket, 0.01),
        [("concave", 8), ("convex", 16)].into()
    );
    // The uprights filleted: each is a cylinder, smooth along both sides.
    let upright: Vec<EdgeBlend> = pocket
        .edges()
        .filter(|&e| edge_bend(&pocket, e) == Ok(EdgeBend::Concave))
        .filter(|&e| {
            let e = pocket.edge(e).unwrap();
            let [a, b] = [e.start, e.end].map(|v| pocket.vertex(v).unwrap().point);
            (a.z - b.z).abs() > 0.5
        })
        .map(|e| EdgeBlend {
            edge: pocket.edge(e).unwrap().name,
            kind: BlendKind::Fillet { radius: 0.25 },
        })
        .collect();
    assert_eq!(upright.len(), 4);
    let round = blend(OpKey(3), &pocket, &upright).unwrap().0;
    let n = count(&round, 0.005);
    assert_eq!((n["smooth"], n["concave"]), (8, 8), "{n:?}");
}

#[test]
fn free_form_and_turned_faces_are_read_too() {
    let k = OpKey(1);
    let block = primitive::block(k, 4.0, 4.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let boss = primitive::cylinder(OpKey(2), 1.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut with = apply(BooleanOp::Unite, &block, &boss, at(2.0, 2.0, 0.5));
    let want = [("concave", 1), ("convex", 13)].into();
    assert_eq!(count(&with, 0.01), want);
    ryukei_testkit::nurbs::convert_body(&mut with).unwrap();
    assert_eq!(count(&with, 0.01), want);
}

/// A square loft whose fourth side has a fifth corner in its middle, out
/// by `low` at the bottom and by `high` at the top: with one of them in,
/// that edge starts one way and ends the other.
fn bulged(low: f64, high: f64) -> Body {
    let section = |z: f64, out: f64| {
        let c = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [1.0, 2.0 + out],
            [0.0, 2.0],
        ];
        let segments = (0..5)
            .map(|i| {
                let [p, q] = [c[i], c[(i + 1) % 5]].map(|[x, y]| Point2::new(x, y));
                Segment {
                    key: SegmentKey(1 + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect();
        ValidProfile::new(Profile {
            frame: Frame::new(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            loops: vec![Loop {
                key: LoopKey(1),
                segments,
            }],
        })
        .unwrap()
    };
    let sections = [section(0.0, low), section(2.0, high)];
    loft(OpKey(1), &sections, &LoftOptions::default())
        .unwrap()
        .0
}

#[test]
fn an_edge_that_changes_or_has_one_face_is_refused() {
    let refused = |b: &Body| -> Vec<BendRefusal> {
        b.edges().filter_map(|e| edge_bend(b, e).err()).collect()
    };
    assert_eq!(refused(&bulged(0.3, 0.2)), []);
    // Flat in its very middle, and somewhere no sample is, where only the
    // crossing can't be signed.
    assert_eq!(refused(&bulged(0.3, -0.3)), [BendRefusal::Changes]);
    let r = refused(&bulged(0.3, -0.17));
    assert!(
        r == [BendRefusal::Changes] || r == [BendRefusal::Uncertain],
        "{r:?}"
    );
    // A sheet's rim.
    let block = primitive::block(OpKey(1), 4.0, 4.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let face = block.face(block.faces().next().unwrap()).unwrap().name;
    let sheet = ryukei::sheet::extract(OpKey(4), &block, &[face]).unwrap().0;
    assert_eq!(refused(&sheet), [BendRefusal::Open; 4]);
    let gone = block.edges().last().unwrap();
    assert_eq!(edge_bend(&sheet, gone), Err(BendRefusal::NotAnEdge));
}

/// Seeded booleans of primitives.
#[test]
fn seeded_edges_bend_as_the_body_round_them_does() {
    use ryukei_testkit::boolean_bytes::solid;
    use ryukei_testkit::euler_script::Bytes;
    let (mut held, mut refused) = (0u64, 0);
    let seeds = if cfg!(debug_assertions) { 12u64 } else { 400 };
    for seed in 0..seeds {
        let mut x = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1;
        let data: Vec<u8> = (0..64)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        let mut bytes = Bytes::new(&data);
        let (Some(a), Some(b)) = (solid(&mut bytes), solid(&mut bytes)) else {
            continue;
        };
        let op = [BooleanOp::Unite, BooleanOp::Subtract][(seed % 2) as usize];
        let tool = Tool {
            key: ToolKey(1),
            body: &b,
            place: Rigid::IDENTITY,
        };
        let Ok((body, _)) = boolean(OpKey(9), op, &a, &[tool]) else {
            continue;
        };
        for e in body.edges() {
            let bend = edge_bend(&body, e);
            let edge = body.edge(e).unwrap();
            let c = body.curve(edge.curve).unwrap();
            let long = c
                .point(edge.interval[0])
                .distance(c.point(edge.interval[0] + 0.4 * (edge.interval[1] - edge.interval[0])));
            // The circle must see only these two faces.
            let r = 1e-4;
            if long < 0.05 {
                continue;
            }
            let part = inside(&body, e, 0.47, r);
            // Too near a straight run for 72 points to tell.
            if (part - 0.5).abs() < 0.05 {
                continue;
            }
            match bend {
                Ok(EdgeBend::Convex) => assert!(part < 0.5, "{seed}: {part}"),
                Ok(EdgeBend::Concave) => assert!(part > 0.5, "{seed}: {part}"),
                Ok(EdgeBend::Smooth) => panic!("{seed}: smooth at {part}"),
                Err(_) => {
                    refused += 1;
                    continue;
                }
            }
            held += 1;
        }
    }
    assert!(
        held > 2 * seeds && refused * 20 < held,
        "{held} held, {refused} refused"
    );
}
