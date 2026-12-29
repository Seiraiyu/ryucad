//! The proof that an empty intersection is wrong ([`shared`], #2354), both
//! ways: solids that share a volume are proven to, and those that only
//! touch, or overlap by less than a touch reaches, never are.

use super::*;
use crate::geom::{Frame, UnitVector3, Vector3};
use crate::primitive;

/// Whether the proof finds a volume the target shares with the tools.
fn proven(target: &Body, tools: &[&Body]) -> bool {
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
    let ops = place::operands(target, &tools).unwrap();
    let table = table::build(&ops, m).unwrap();
    shared(&ops, &table, m).is_some()
}

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

/// Poses off every axis, and none.
fn poses() -> [Rigid; 3] {
    let tilted = |o: [f64; 3], z: [f64; 3]| {
        let [z, x] = [z, [1.0, -0.4, 0.3]].map(|[x, y, z]| Vector3::new(x, y, z));
        Rigid::from_frame(&Frame::new(Point3::new(o[0], o[1], o[2]), z, x).unwrap())
    };
    [
        Rigid::IDENTITY,
        tilted([0.2, -0.1, 0.4], [0.3, 0.5, 0.8]),
        tilted([-1.0, 2.0, 0.7], [-0.6, 0.1, 0.2]),
    ]
}

/// A centimetre cube, its low corner at `place`'s origin.
fn cube(key: u128, place: &Rigid) -> Body {
    primitive::block(OpKey(key), 0.01, 0.01, 0.01, place)
        .unwrap()
        .0
}

fn cone(key: u128, place: &Rigid) -> Body {
    primitive::cone(OpKey(key), 0.01, 0.02, place).unwrap().0
}

fn cylinder(key: u128, place: &Rigid) -> Body {
    primitive::cylinder(OpKey(key), 0.005, 0.01, place)
        .unwrap()
        .0
}

/// Overlaps no deeper than a touch's reach: apart, touching, and within
/// tolerance or a few tolerances of it.
const SLIGHT: [f64; 8] = [-1e-6, -1e-8, 0.0, 1e-9, 1e-8, 5e-8, 2e-7, 9e-7];

#[test]
fn solids_that_only_touch_are_never_proven_to_share_a_volume() {
    for pose in poses() {
        let put = |x: f64, y: f64, z: f64| pose.then_after(&at(x, y, z));
        for d in SLIGHT {
            let a = cube(1, &put(0.0, 0.0, 0.0));
            let (l, half) = (0.01 - d, 0.005);
            for (what, b) in [
                ("a whole face", cube(2, &put(l, 0.0, 0.0))),
                ("part of a face", cube(2, &put(l, half, -half))),
                ("an edge", cube(2, &put(l, l, 0.0))),
                ("part of an edge", cube(2, &put(l, l, half))),
                ("a corner", cube(2, &put(l, l, l))),
                ("a cylinder's end", cylinder(2, &put(half, half, l))),
                ("a cylinder's side", cylinder(2, &put(0.015 - d, half, 0.0))),
                ("a cone's base", cone(2, &put(half, half, l))),
                ("a cone's tip", cone(2, &put(half, half, -0.02 + d))),
            ] {
                assert!(!proven(&a, &[&b]), "{what}, {d:e} deep");
                assert!(!proven(&b, &[&a]), "{what}, {d:e} deep, the other way");
            }
        }
    }
}

#[test]
fn an_edge_inside_the_other_solid_proves_a_shared_volume() {
    for pose in poses() {
        let put = |x: f64, y: f64, z: f64| pose.then_after(&at(x, y, z));
        let a = cube(1, &put(0.0, 0.0, 0.0));
        for d in [3e-6, 1e-4, 4e-3] {
            let (l, half) = (0.01 - d, 0.005);
            for (what, b) in [
                ("a corner", cube(2, &put(l, l, l))),
                ("an edge", cube(2, &put(l, l, half))),
                ("a whole edge", cube(2, &put(l, l, 0.0))),
                ("part of a face", cube(2, &put(l, half, half))),
                ("a cylinder's end", cylinder(2, &put(half, half, l))),
            ] {
                assert!(proven(&a, &[&b]), "{what}, {d:e} deep");
                assert!(proven(&b, &[&a]), "{what}, {d:e} deep, the other way");
            }
        }
        // One inside the other, no face meeting any.
        let inner = primitive::block(OpKey(3), 1e-3, 1e-3, 1e-3, &put(4e-3, 4e-3, 4e-3));
        let inner = inner.unwrap().0;
        assert!(proven(&a, &[&inner]) && proven(&inner, &[&a]));
    }
}

/// The tools are their union: any of them sharing a volume with the target
/// is proof, and tools sharing one with each other alone are none.
#[test]
fn with_several_tools_only_a_volume_of_the_targets_is_proof() {
    let a = cube(1, &Rigid::IDENTITY);
    let [touching, overlapping, beside] =
        [(2, 0.01), (3, 0.006), (4, 0.013)].map(|(k, x)| cube(k, &at(x, 0.002, 0.003)));
    assert!(!proven(&a, &[&touching, &beside]));
    assert!(proven(&a, &[&touching, &overlapping]));
    assert!(proven(&a, &[&overlapping, &touching]));
}

/// Leaning against each other: a cone's side along a ruling, a cylinder on
/// a cube's edge, tips together.
#[test]
fn solids_touching_along_a_line_or_at_tips_are_never_proven() {
    let half = crate::math::atan2(0.01, 0.02);
    let a = cone(1, &Rigid::IDENTITY);
    let tip = at(0.0, 0.0, 0.02);
    // The second cone's axis twice the half angle off the first's.
    let beside = |angle: f64| {
        cone(
            2,
            &tip.then_after(&Rigid::rotation(UnitVector3::X, angle))
                .then_after(&at(0.0, 0.0, -0.02)),
        )
    };
    for off in [0.0, 1e-9, 1e-7, 1e-5] {
        assert!(!proven(&a, &[&beside(2.0 * half + off)]));
    }
    assert!(!proven(&a, &[&beside(core::f64::consts::PI)]));
}
