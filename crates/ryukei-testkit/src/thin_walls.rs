//! A plate whose curved side walls are about as tall as a mesh's chord
//! (#1843, plan 38.D): a raised logo's walls, 10 µm tall on a label 38 mm
//! across.

use core::f64::consts::TAU;
use ryukei::geom::{Curve2, Frame, KnotVector, Line2, NurbsCurve2, Point2, Vector2, Vector3};
use ryukei::math;
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use ryukei::topo::Body;
use std::sync::Arc;

/// The radius of the plate's corners, in metres.
pub const RADIUS: f64 = 0.0189;

/// How far a curved side's second control point lies from its first.
const NEAR: f64 = 1e-6;

/// The angle a curved side leaves its first corner at, off the straight
/// line to the next.
const ASKEW: f64 = 1.5;

/// A regular polygon of `sides` sides (a multiple of five) extruded by
/// `height`, five of its sides quadratic splines that turn sharply within
/// a micrometre of their first corner and then run straight.
///
/// # Panics
///
/// When `sides` isn't a positive multiple of five of ten or more.
pub fn thin_walls(sides: usize, height: f64) -> Body {
    assert!(sides >= 10 && sides.is_multiple_of(5), "{sides} sides");
    let corner = |i: usize| {
        let (s, c) = math::sin_cos(TAU * (i % sides) as f64 / sides as f64);
        Point2::new(RADIUS * c, RADIUS * s)
    };
    let segments = (0..sides)
        .map(|i| {
            let (p, q) = (corner(i), corner(i + 1));
            let length = p.distance(q);
            let (curve, t1) = if i % (sides / 5) == 0 {
                let d = Vector2::new((q.x - p.x) / length, (q.y - p.y) / length);
                let (s, c) = math::sin_cos(ASKEW);
                let m = Point2::new(
                    p.x + NEAR * (d.x * c - d.y * s),
                    p.y + NEAR * (d.x * s + d.y * c),
                );
                let k = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).expect("a knot vector");
                let n = NurbsCurve2::new(k, vec![p, m, q], None).expect("a quadratic");
                (Curve2::Nurbs2(Arc::new(n)), 1.0)
            } else {
                (Curve2::Line2(Line2::through(p, q).expect("a side")), length)
            };
            Segment {
                key: SegmentKey(i as u128 + 1),
                curve,
                t0: 0.0,
                t1,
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
    .expect("a convex profile");
    extrude(OpKey(1), &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, height)
        .expect("a prism")
        .0
}

/// [`thin_walls`] as `ryukei::codec` writes it, for ryukei's own unit
/// tests, whose `Body` is another crate's type.
pub fn thin_walls_bytes(sides: usize, height: f64) -> Vec<u8> {
    ryukei::codec::encode_body(&thin_walls(sides, height))
}
