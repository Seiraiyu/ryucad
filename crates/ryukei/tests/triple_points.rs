//! Points where faces of three operands meet, each found once along every
//! two faces' curve.

use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::{OpKey, ToolKey};
use ryukei::primitive;
use ryukei::topo::Body;

fn volume(b: &Body) -> f64 {
    let options = MassOptions {
        chord: Some(1e-2),
        ..MassOptions::default()
    };
    mass(b, 1.0, &options).unwrap().volume.value()
}

/// A ball less a ring and a larger ball that nearly touch along it: a
/// crescent 0.18 mm deep is left between the two. The ring and the larger
/// ball cross at 0.08 rad where they meet the ball, so the corner of all
/// three was three vertices up to 60 nm apart, and the crescent ran on
/// into its neighbours: lost once, and then refused
/// (#2760).
#[test]
fn a_crescent_between_two_tools_nearly_tangent_is_kept() {
    let ball = primitive::sphere(OpKey(1), 0.04, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let ring = primitive::torus(OpKey(2), 0.048, 0.012, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let larger = primitive::sphere(OpKey(3), 0.065, &Rigid::IDENTITY)
        .unwrap()
        .0;
    for off in [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, -1e-4),
        Vector3::new(0.0, 0.0, 1e-3),
        Vector3::new(-1e-3, 0.0, 0.0),
        Vector3::new(6e-5, 6.4e-5, 4.8e-5),
    ] {
        let at = Vector3::new(0.01, 0.015, 0.0);
        let to = Vector3::new(0.005, 0.025, -0.02) + off;
        let tools = [
            Tool {
                key: ToolKey(1),
                body: &ring,
                place: Rigid::translation(at),
            },
            Tool {
                key: ToolKey(2),
                body: &larger,
                place: Rigid::translation(to),
            },
        ];
        let run = |op| {
            boolean(OpKey(9), op, &ball, &tools)
                .unwrap_or_else(|e| panic!("{off:?} {op:?}: {e:?}"))
                .0
        };
        let less = run(BooleanOp::Subtract);
        // How deep a point is in the ball and out of both tools, by their
        // formulas.
        let deep = |p: Point3| {
            let o = p.to_vector();
            let q = o - at;
            let ring = Vector3::new(Vector3::new(q.x, q.y, 0.0).length() - 0.048, q.z, 0.0)
                .length()
                - 0.012;
            (0.04 - o.length()).min(ring).min((o - to).length() - 0.065)
        };
        let mut seen = 0;
        for i in 0..125 {
            for j in 0..60 {
                for k in 0..30 {
                    let at = |low: f64, n: i32| low + 2e-4 * (f64::from(n) + 0.5);
                    let p = Point3::new(at(-0.024, i), at(-0.042, j), at(-0.012, k));
                    if deep(p) > 3e-5 {
                        seen += 1;
                        assert_eq!(
                            point_in_body(&less, p).unwrap(),
                            Inclusion::Inside,
                            "{off:?} {p:?}"
                        );
                    }
                }
            }
        }
        assert!(seen > 10, "{off:?}: {seen} points");
        // Nothing lost or counted twice: the ball is its part in the tools
        // and its part out of them, and the union is the tools and the
        // latter.
        let kept = volume(&less);
        let both = boolean(
            OpKey(8),
            BooleanOp::Unite,
            &ring,
            &[Tool {
                key: ToolKey(1),
                body: &larger,
                place: Rigid::translation(to - at),
            }],
        )
        .unwrap()
        .0;
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6 * b, "{off:?}: {a} is not {b}");
        near(kept + volume(&run(BooleanOp::Intersect)), volume(&ball));
        near(volume(&run(BooleanOp::Unite)), kept + volume(&both));
    }
}

/// A ring's 1 µm edge cut by two blocks whose sides cross 1.2 nm under it:
/// two corners of the same three faces 0.1 µm apart. Taken for one corner,
/// the cut was lost and the whole ring came back, `check` finding nothing.
#[test]
fn two_corners_a_tenth_of_a_micron_apart_are_not_one() {
    let (r, far, gap) = (1e-6, 2e-5, 1.02e-7);
    let under = ryukei::math::sqrt(r * r - gap * gap / 4.0);
    let moved = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
    let about = |x, y, z, a| Rigid::rotation(UnitVector3::exact(Vector3::new(x, y, z)).unwrap(), a);
    let ring = primitive::torus(OpKey(1), far, r, &moved(-far, 0.0, 0.0))
        .unwrap()
        .0;
    let l = 6.0 * r;
    let block = primitive::block(OpKey(2), l, l, l, &moved(-l / 3.0, 0.0, 0.0))
        .unwrap()
        .0;
    let at = |turn| {
        moved(under, 0.0, 0.0)
            .then_after(&about(1.0, 0.0, 0.0, 0.05))
            .then_after(&moved(0.0, 0.0, -l / 2.0))
            .then_after(&about(0.0, 0.0, 1.0, turn))
    };
    let tools = [(1, -0.8), (2, -0.5)].map(|(key, turn)| Tool {
        key: ToolKey(key),
        body: &block,
        place: at(turn),
    });
    let fine = MassOptions {
        chord: Some(r / 20.0),
        ..MassOptions::default()
    };
    let volume = |b: &Body| mass(b, 1.0, &fine).unwrap().volume.value();
    // Cut, by a hundredth of it, or refused: never whole.
    if let Ok((cut, _)) = boolean(OpKey(9), BooleanOp::Subtract, &ring, &tools) {
        assert!(volume(&cut) < 0.99 * volume(&ring));
    }
}
