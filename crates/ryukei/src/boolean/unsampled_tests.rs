//! The mark on the edges of a tool's cut that holds a curve the samples
//! along its section missed (#2344) reaches every such edge of the body: a
//! lost one would let a bad body through unlooked at.

use super::*;
use crate::geom::Vector3;
use crate::intersect::{FaceMeet, Stretch, face_face_in};

/// A box by its low corner and size, in millimetres.
fn block(key: u128, at: [f64; 3], size: [f64; 3]) -> Body {
    let [x, y, z] = at.map(|v| v * 1e-3);
    let [w, d, h] = size.map(|v| v * 1e-3);
    let place = Rigid::translation(Vector3::new(x, y, z));
    crate::primitive::block(OpKey(key), w, d, h, &place)
        .unwrap()
        .0
}

/// The body, its marked edges, what each of its edges came from, and the
/// stretches of the tools with a missed one.
fn made(op: BooleanOp, tools: &[Body]) -> (Body, Vec<EdgeId>, merge::Sources, Vec<Stretch>) {
    let cone = crate::primitive::cone(OpKey(1), 0.1, 0.1, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools: Vec<Tool> = tools
        .iter()
        .zip(1..)
        .map(|(body, k)| Tool {
            key: ToolKey(k),
            body,
            place: Rigid::IDENTITY,
        })
        .collect();
    // unmetered: a unit test
    let m = &Meter::free();
    let key = OpKey(100);
    let ops = place::operands(&cone, &tools).unwrap();
    let scope = table::Scope::Operands;
    let table = table::build_capped(&ops, scope, None, None, None, m).unwrap();
    let pieces = crate::split::split_all(&ops, &table, m).unwrap();
    let classes = classify::classify(&ops, &table, &pieces, m).unwrap();
    let kept = select::select(op, &pieces, &classes);
    let kept = build::enclosing_something(&ops, &table, kept);
    let built = build::build(&ops, &table, &kept, key, m).unwrap();
    let (body, sources) = merged(key, &ops, &table, &kept, built, m).unwrap();
    // The stretches of every tool with a missed one, from the faces
    // themselves.
    let mut met = Vec::new();
    for (i, x) in ops.iter().enumerate() {
        for (j, y) in ops.iter().enumerate().skip(i + 1) {
            for (f, g) in x.faces().flat_map(|f| y.faces().map(move |g| (f, g))) {
                let meet = face_face_in((x, f), (y, g), m).unwrap();
                if let FaceMeet::Meet { stretches, .. } = meet {
                    met.extend(stretches.into_iter().map(|s| ([i, j], s)));
                }
            }
        }
    }
    let of: BTreeSet<usize> = met
        .iter()
        .filter(|(_, s)| s.unsampled)
        .flat_map(|(ops, _)| *ops)
        .filter(|&op| op > 0)
        .collect();
    let missed = met
        .into_iter()
        .filter(|(ops, _)| ops.iter().any(|op| of.contains(op)))
        .map(|(_, s)| s)
        .collect();
    let marked = edges_from(&sources, |g| table.watched(g, m));
    (body, marked, sources, missed)
}

/// The edges marked are those that lie on a stretch of such a tool, all of
/// them and no other: how many.
fn marks_hold(body: &Body, marked: &[EdgeId], missed: &[Stretch]) -> usize {
    assert!(!missed.is_empty(), "no stretch was missed by the samples");
    for e in body.edges() {
        let edge = &body.edges[e];
        let [t0, t1] = edge.interval;
        // A merged edge runs along more than one.
        let holds = |s: &Stretch, p: Point3| {
            let foot = s.curve.project(p);
            let turn = s.curve.period().unwrap_or(0.0);
            foot.distance <= 1e-7
                && [-turn, 0.0, turn].iter().any(|d| {
                    let t = foot.param + d;
                    s.range[0] - 1e-9 <= t && t <= s.range[1] + 1e-9
                })
        };
        let on = (1..8).all(|k| {
            let p = body.curves[edge.curve].point(t0 + (t1 - t0) * f64::from(k) / 8.0);
            missed.iter().any(|s| holds(s, p))
        });
        assert_eq!(marked.contains(&e), on, "{e:?} {:?}", body.edges[e]);
    }
    marked.len()
}

/// The issue's 2 mm box in the side of a 100 mm cone.
#[test]
fn an_edge_of_a_missed_stretch_is_marked() {
    let tool = [block(2, [80.0, -1.0, 10.0], [2.0, 2.0, 30.0])];
    for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
        let (body, marked, _, missed) = made(op, &tool);
        assert!(marks_hold(&body, &marked, &missed) > 0, "{op:?}");
    }
}

/// A slab across the box cuts its edges in two: both parts are marked.
#[test]
fn both_parts_of_a_split_edge_are_marked() {
    let one = block(2, [80.0, -1.0, 10.0], [2.0, 2.0, 30.0]);
    let slab = block(3, [79.0, -2.0, 18.9], [4.0, 4.0, 0.2]);
    let (body, whole, _, missed) = made(BooleanOp::Subtract, std::slice::from_ref(&one));
    let before = marks_hold(&body, &whole, &missed);
    let (body, marked, _, missed) = made(BooleanOp::Subtract, &[one, slab]);
    let after = marks_hold(&body, &marked, &missed);
    assert!(after > before, "{before} edges, then {after}");
}

/// A tool whose curves the samples all saw is left alone beside one with a
/// missed curve: only the second's edges are marked.
#[test]
fn a_tool_without_a_missed_curve_is_not_marked() {
    let small = block(2, [80.0, -1.0, 10.0], [2.0, 2.0, 30.0]);
    let large = block(3, [-80.0, -30.0, 10.0], [60.0, 60.0, 95.0]);
    let (body, alone, _, missed) = made(BooleanOp::Subtract, std::slice::from_ref(&small));
    let one = marks_hold(&body, &alone, &missed);
    let (body, marked, _, missed) = made(BooleanOp::Subtract, &[small, large]);
    assert_eq!(marks_hold(&body, &marked, &missed), one);
}

/// Two boxes end to end through the cone's base, their sides in one plane:
/// the base's edges either side of where they meet become one, marked for
/// both.
#[test]
fn an_edge_merged_from_two_is_marked() {
    let tools = [
        block(2, [80.0, -1.0, -10.0], [2.0, 2.0, 50.0]),
        block(3, [82.0, -1.0, -10.0], [2.0, 2.0, 50.0]),
    ];
    let (body, marked, sources, missed) = made(BooleanOp::Subtract, &tools);
    marks_hold(&body, &marked, &missed);
    assert!(marked.iter().any(|e| sources.edges[e].len() > 1));
}

/// A second look's body stands in for a refusal, so it is looked at along
/// its whole section, with no curve the samples missed (#2337): this post's
/// floor is 50 nm under the height its side touches a slim cone at, and the
/// samples see every curve found, but the section is open and the unite
/// would drop the post.
#[test]
fn a_second_looks_body_is_looked_at_along_its_whole_section() {
    let (cone, _) = crate::primitive::cone(OpKey(1), 0.01, 0.05, &Rigid::IDENTITY).unwrap();
    let post = block(2, [6.0, -1.0, 11.99995], [2.0, 2.0, 8.0]);
    let tool = [Tool {
        key: ToolKey(1),
        body: &post,
        place: Rigid::IDENTITY,
    }];
    // unmetered: a unit test
    let m = &Meter::free();
    let look = || boolean_look_in(OpKey(100), BooleanOp::Unite, &cone, &tool, None, &[], m);
    let refused = m.second_look(look);
    assert!(
        matches!(
            refused,
            Err(Error::InvalidBoolean(BooleanError::Uncertain { .. }))
        ),
        "{:?}",
        refused.map(|(body, _)| crate::check::check_intersections(&body))
    );
}

/// What a first look builds with a flat face crossing itself or another is
/// refused, whether the samples missed a curve (the first) or saw them all
/// (#2353); a second look puts the touch those come of on the curves
/// beside it, and answers (#2352).
#[test]
fn a_first_look_refuses_faces_that_cross_and_a_second_builds() {
    for (r, h, size, at) in [
        (0.01, 0.05, [1.6, 0.8, 4.0], [6.4, -0.16, 5.99997]),
        (0.01, 0.1, [3.0, 1.0, 28.0], [3.0, -0.35, 41.99998]),
        (0.01, 0.1, [3.0, 1.0, 28.0], [3.0, -0.35, 41.99995]),
    ] {
        let (cone, _) = crate::primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap();
        let post = block(2, at, size);
        let tool = [Tool {
            key: ToolKey(1),
            body: &post,
            place: Rigid::IDENTITY,
        }];
        // unmetered: a unit test
        let m = &Meter::free();
        let look = || boolean_look_in(OpKey(100), BooleanOp::Unite, &cone, &tool, None, &[], m);
        let (first, more) = m.noting(look);
        assert!(
            matches!(
                first,
                Err(Error::InvalidBoolean(BooleanError::Uncertain { .. }))
            ),
            "{at:?}: {:?}",
            first.map(|(body, _)| crate::check::check_intersections(&body))
        );
        assert!(more, "{at:?}");
        let (body, _) = m.second_look(look).unwrap();
        assert!(usable(&body, m), "{at:?}");
    }
}
