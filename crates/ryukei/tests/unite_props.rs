//! `unite_loops` against the slab union: seeded overlapping squares,
//! rectangles and circles, united in 2D and, each extruded a metre on its
//! own, by the boolean in 3D; the region's area is the solid's volume
//! (ryucad 55.A, design 1529). All counterclockwise, all clockwise, which
//! is the same region, and two in opposite directions, whose windings
//! cancel where they overlap (#1943).

use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Rigid, Vector2, Vector3};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::{OpKey, ToolKey};
use ryukei::sweep::{
    Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude, unite_loops,
};
use ryukei::topo::Body;
use ryukei::{Error, ProfileError};
use ryukei_testkit::Lcg;
use ryukei_testkit::mesh::volume_and_area;

fn rect(key: u128, x: f64, y: f64, w: f64, h: f64) -> Loop {
    let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    Loop {
        key: LoopKey(key),
        segments: (0..4)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % 4]);
                let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
                Segment {
                    key: SegmentKey(key * 10 + i as u128),
                    curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                    t0: 0.0,
                    t1: p.distance(q),
                }
            })
            .collect(),
    }
}

fn disc(key: u128, x: f64, y: f64, r: f64) -> Loop {
    let f = Frame2::new(Point2::new(x, y), Vector2::new(1.0, 0.0), true).unwrap();
    Loop {
        key: LoopKey(key),
        segments: vec![Segment {
            key: SegmentKey(key * 10),
            curve: Curve2::Circle2(Circle2::new(f, r).unwrap()),
            t0: 0.0,
            t1: core::f64::consts::TAU,
        }],
    }
}

fn region_area(p: &ValidProfile) -> f64 {
    p.lumps()
        .iter()
        .map(|l| l.outer.area + l.holes.iter().map(|h| h.area).sum::<f64>())
        .sum()
}

/// `l` the other way round.
fn reversed(mut l: Loop) -> Loop {
    l.segments.reverse();
    for s in &mut l.segments {
        (s.t0, s.t1) = (s.t1, s.t0);
    }
    l
}

/// `n` seeded loops of `case`, counterclockwise.
fn seeded(g: &mut Lcg, case: u128, n: usize) -> Vec<Loop> {
    (0..n)
        .map(|i| {
            let k = case * 100 + i as u128 + 1;
            let (x, y) = (g.next_f64(0.0, 2.0), g.next_f64(0.0, 2.0));
            if g.next_f64(0.0, 1.0) < 0.5 {
                rect(k, x, y, g.next_f64(0.5, 2.0), g.next_f64(0.5, 2.0))
            } else {
                disc(k, x, y, g.next_f64(0.3, 1.2))
            }
        })
        .collect()
}

fn volume(body: &Body) -> f64 {
    volume_and_area(&tessellate(body, &MeshParams::new(1e-4, 0.05)).unwrap()).0
}

/// Each loop extruded a metre on its own, whichever way round it is, and
/// their union.
fn slabs(loops: &[Loop]) -> (Vec<Body>, Body) {
    let solids: Vec<Body> = loops
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let p = ValidProfile::new(Profile {
                frame: Frame::WORLD,
                loops: vec![l.clone()],
            })
            .unwrap();
            let up = Vector3::new(0.0, 0.0, 1.0);
            extrude(OpKey(100 + i as u128), &p, up, 0.0, 1.0).unwrap().0
        })
        .collect();
    let tools: Vec<Tool> = solids[1..]
        .iter()
        .enumerate()
        .map(|(i, b)| Tool {
            key: ToolKey(i as u128 + 1),
            body: b,
            place: Rigid::IDENTITY,
        })
        .collect();
    let (slab, _) = boolean(OpKey(9), BooleanOp::Unite, &solids[0], &tools).unwrap();
    (solids, slab)
}

/// Sixteen seeded cases, each `turned`, against the slabs' union.
fn unions_match(turned: fn(Loop) -> Loop) {
    let mut g = Lcg::new(0x5545_0055);
    let mut checked = 0;
    for case in 0..16u128 {
        let n = 2 + (case % 3) as usize;
        let loops: Vec<Loop> = seeded(&mut g, case, n).into_iter().map(turned).collect();
        let united = match unite_loops(OpKey(7), Frame::WORLD, loops.clone()) {
            Ok(u) => u,
            // A seeded touch within resolution is a typed refusal, not a bug.
            Err(Error::InvalidProfile(_)) => continue,
            Err(e) => panic!("case {case}: {e:?}"),
        };
        let (_, slab) = slabs(&loops);
        let volume = volume(&slab);
        let area = region_area(&united.profile);
        assert!(
            (area - volume).abs() <= 1e-3 * volume,
            "case {case}: {area} against {volume}"
        );
        // A slab has no voids: one solid region a lump, beside the outer one.
        assert_eq!(
            united.profile.lumps().len(),
            slab.regions().count() - 1,
            "case {case}"
        );
        checked += 1;
    }
    assert!(checked >= 12, "most cases unite: {checked}");
}

#[test]
fn seeded_unions_have_the_slab_unions_area() {
    unions_match(|l| l);
}

#[test]
fn clockwise_loops_unite_as_counterclockwise_ones_do() {
    unions_match(reversed);
}

/// Two loops in opposite directions leave what is in exactly one of them.
/// Where they cross, its two sides meet at the crossings alone, which no
/// profile may, so the union is refused as touching.
#[test]
fn opposite_loops_cancel_where_they_overlap() {
    let mut g = Lcg::new(0x5545_1943);
    let (mut apart, mut nested, mut crossed) = (0, 0, 0);
    for case in 0..48u128 {
        let mut loops = seeded(&mut g, case, 2);
        let b = loops.pop().unwrap();
        loops.push(reversed(b));
        let (solids, slab) = slabs(&loops);
        let (a, b, both) = (volume(&solids[0]), volume(&solids[1]), volume(&slab));
        let shared = a + b - both;
        let united = unite_loops(OpKey(7), Frame::WORLD, loops);
        // How far a slab's mesh may be off its volume.
        let near = 1e-3 * both;
        if shared > near && shared < a.min(b) - near {
            assert!(
                matches!(
                    united,
                    Err(Error::InvalidProfile(ProfileError::Touching { .. }))
                ),
                "case {case}: {united:?}"
            );
            crossed += 1;
            continue;
        }
        let area = region_area(
            &united
                .unwrap_or_else(|e| panic!("case {case}: {e:?}"))
                .profile,
        );
        let one = a + b - 2.0 * shared;
        assert!(
            (area - one).abs() <= 2.0 * near,
            "case {case}: {area} against {one}"
        );
        if shared > near {
            nested += 1;
        } else {
            apart += 1;
        }
    }
    eprintln!("{apart} apart, {nested} nested, {crossed} crossed");
    assert!(apart >= 3 && nested >= 3 && crossed >= 3);
}
