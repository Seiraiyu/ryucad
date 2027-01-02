//! The self-intersection check on an edge a blend carried a little past
//! its spline pcurve, which still fits it (#2972): the half of the edge
//! wholly off the pcurve's domain had no pieces, and the check panicked.

use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, UnitVector3, Vector3};
use ryukei::math::{hypot, sin_cos};
use ryukei::name::{Name, OpKey};
use ryukei::primitive;
use ryukei::topo::Body;
use std::f64::consts::PI;

const MM: f64 = 1e-3;

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x * MM, y * MM, z * MM))
}

/// A plate with two holes that cross and a boss over them.
fn crossed() -> Body {
    let mut b = primitive::block(
        OpKey(1),
        24.0 * MM,
        24.0 * MM,
        4.0 * MM,
        &at(-12.0, -12.0, -4.0),
    )
    .unwrap()
    .0;
    let rounds = [
        (
            BooleanOp::Subtract,
            1.0,
            0.45754762640425245,
            0.8,
            -2.0,
            7.0,
            1.0,
        ),
        (
            BooleanOp::Subtract,
            0.5,
            0.3064180044266057,
            0.0,
            -5.0,
            7.0,
            0.0,
        ),
        (
            BooleanOp::Unite,
            1.5,
            0.6240626548280546,
            0.8,
            -1.0,
            1.5,
            PI,
        ),
    ];
    for (k, (op, r, off, turns, z, h, spin)) in (0u128..).zip(rounds) {
        let (s, c) = sin_cos(turns * PI);
        let place = at(off * c, off * s, z).then_after(&Rigid::rotation(UnitVector3::Z, spin));
        let t = primitive::cylinder(OpKey(10 + k), r * MM, h * MM, &place)
            .unwrap()
            .0;
        let tool = Tool {
            key: ToolKey(1),
            body: &t,
            place: Rigid::IDENTITY,
        };
        b = boolean(OpKey(100 + k), op, &b, &[tool]).unwrap().0;
    }
    b
}

/// The edges that aren't upright, the nearest the plate's middle first.
fn level(b: &Body) -> Vec<Name> {
    let mut edges: Vec<(f64, Name)> = b
        .edges()
        .filter_map(|id| {
            let e = b.edge(id).unwrap();
            let c = b.curve(e.curve).unwrap();
            let (p, q) = (c.point(e.interval[0]), c.point(e.interval[1]));
            let upright = hypot(p.x - q.x, p.y - q.y) < 1e-7 && e.start != e.end;
            (!upright).then_some((hypot(p.x, p.y).min(hypot(q.x, q.y)), e.name))
        })
        .collect();
    edges.sort_by(|a, b| a.partial_cmp(b).unwrap());
    edges.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn an_edge_carried_past_its_pcurve_is_checked() {
    let b = crossed();
    assert_eq!(check(&b), []);
    assert_eq!(check_intersections(&b), []);
    let names = level(&b);
    for (i, kind) in [
        (
            0,
            BlendKind::Chamfer(Chamfer::Equal {
                distance: 0.05 * MM,
            }),
        ),
        (1, BlendKind::Fillet { radius: 0.1 * MM }),
    ] {
        let edge = EdgeBlend {
            edge: names[i],
            kind,
        };
        let r = blend(OpKey(900), &b, &[edge]).unwrap().0;
        // The pcurve itself is #2962's: here only that the check answers.
        assert_eq!(check_intersections(&r), [], "{i}");
    }
}
