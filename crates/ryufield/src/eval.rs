//! The evaluators over one [`Tape`]: points in f64 through `ryukei::math`,
//! and boxes in outward-rounded intervals through `ryukei::interval`,
//! which also say which `Min` and `Max` a box decides.

use crate::tape::{Choice, Op, Tape};
use crate::tpms;
use ryukei::interval::Interval;
use ryukei::math;

/// The field's value at `p`, in f64: the same bits on every platform.
pub fn point(tape: &Tape, p: [f64; 3], regs: &mut Vec<f64>) -> f64 {
    regs.clear();
    for op in tape.ops() {
        let r = |i: u32| regs[i as usize];
        let v = match *op {
            Op::X => p[0],
            Op::Y => p[1],
            Op::Z => p[2],
            Op::Const(c) => c,
            Op::Add(a, b) => r(a) + r(b),
            Op::Sub(a, b) => r(a) - r(b),
            Op::Mul(a, b) => r(a) * r(b),
            Op::AddC(a, c) => r(a) + c,
            Op::MulC(a, c) => r(a) * c,
            Op::Neg(a) => -r(a),
            Op::Abs(a) => r(a).abs(),
            Op::Square(a) => r(a) * r(a),
            Op::Sqrt(a) => math::sqrt(r(a).max(0.0)),
            Op::Min(a, b) => r(a).min(r(b)),
            Op::Max(a, b) => r(a).max(r(b)),
            Op::Tpms {
                kind,
                x,
                y,
                z,
                k,
                limit,
            } => tpms::point(kind, [r(x), r(y), r(z)], k, limit),
            Op::Distance { x, y, z, src, side } => tape.source(src).point(side, [r(x), r(y), r(z)]),
        };
        regs.push(v);
    }
    *regs.last().expect("a tape has an output")
}

/// An interval holding the field's exact value at every point of the
/// box `b`, and, in `choices`, each `Min` and `Max` the box decides.
///
/// "Exact" is the tape's own real-number meaning, its constants taken as
/// the floats they are: the field *is* what the tape says.
pub fn interval(
    tape: &Tape,
    b: [Interval; 3],
    regs: &mut Vec<Interval>,
    choices: &mut Vec<Choice>,
) -> Interval {
    regs.clear();
    choices.clear();
    for op in tape.ops() {
        let r = |i: u32| regs[i as usize];
        let mut choice = Choice::Both;
        let v = match *op {
            Op::X => b[0],
            Op::Y => b[1],
            Op::Z => b[2],
            Op::Const(c) => Interval::point(c),
            Op::Add(a, c) => r(a) + r(c),
            Op::Sub(a, c) => r(a) - r(c),
            Op::Mul(a, c) => r(a) * r(c),
            Op::AddC(a, c) => r(a) + Interval::point(c),
            Op::MulC(a, c) => r(a) * Interval::point(c),
            Op::Neg(a) => -r(a),
            Op::Abs(a) => r(a).abs(),
            Op::Square(a) => r(a).square(),
            Op::Sqrt(a) => r(a).sqrt().unwrap_or(Interval::point(0.0)),
            Op::Min(a, c) => {
                let (x, y) = (r(a), r(c));
                if x.hi() < y.lo() {
                    choice = Choice::First;
                } else if y.hi() < x.lo() {
                    choice = Choice::Second;
                }
                x.min(y)
            }
            Op::Max(a, c) => {
                let (x, y) = (r(a), r(c));
                if x.lo() > y.hi() {
                    choice = Choice::First;
                } else if y.lo() > x.hi() {
                    choice = Choice::Second;
                }
                x.max(y)
            }
            Op::Tpms {
                kind,
                x,
                y,
                z,
                k,
                limit,
            } => tpms::interval(kind, [r(x), r(y), r(z)], k, limit),
            Op::Distance { x, y, z, src, side } => {
                let (v, proved) = tape.source(src).interval(side, [r(x), r(y), r(z)]);
                if let Some(s) = proved {
                    choice = Choice::Side(s);
                }
                v
            }
        };
        regs.push(v);
        choices.push(choice);
    }
    *regs.last().expect("a tape has an output")
}

/// The field's sign at `p`, certified by the interval at that point
/// alone: `Some(true)` inside (negative), `Some(false)` outside, `None`
/// when rounding can't tell.
pub fn sign(
    tape: &Tape,
    p: [f64; 3],
    regs: &mut Vec<Interval>,
    choices: &mut Vec<Choice>,
) -> Option<bool> {
    let v = interval(tape, p.map(Interval::point), regs, choices);
    if v.hi() < 0.0 {
        Some(true)
    } else if v.lo() > 0.0 {
        Some(false)
    } else {
        None
    }
}

/// The field's gradient at `p` by central differences of step `h`: for
/// normals and estimates, never for decisions.
pub fn gradient(tape: &Tape, p: [f64; 3], h: f64, regs: &mut Vec<f64>) -> [f64; 3] {
    [0, 1, 2].map(|a| {
        let mut q = p;
        q[a] = p[a] + h;
        let f1 = point(tape, q, regs);
        q[a] = p[a] - h;
        let f0 = point(tape, q, regs);
        (f1 - f0) / (2.0 * h)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{BlendOp, Node, Tpms};
    use ryukei::geom::{Rigid, UnitVector3, Vector3};

    fn trees() -> Vec<Node> {
        let ball = |x: f64, r: f64| Node::Ball {
            place: Rigid::translation(Vector3::new(x, 0.0, 0.0)),
            radius: r,
        };
        let tilted = Rigid::rotation(UnitVector3::X, 0.4)
            .then_after(&Rigid::translation(Vector3::new(0.0, 0.1, 0.0)));
        vec![
            ball(0.0, 0.5),
            Node::Box {
                place: tilted,
                size: [0.4, 0.6, 0.8],
            },
            Node::Cylinder {
                place: tilted,
                radius: 0.3,
                height: 0.5,
            },
            Node::Blend {
                of: [Box::new(ball(0.0, 0.4)), Box::new(ball(0.5, 0.3))],
                radius: 0.1,
                op: BlendOp::Union,
            },
            Node::Shell {
                of: Box::new(Node::Subtract {
                    from: Box::new(ball(0.0, 0.5)),
                    minus: Box::new(ball(0.4, 0.2)),
                }),
                thickness: 0.05,
            },
            Node::Intersect(vec![
                Node::Sheet {
                    of: Box::new(Node::Tpms {
                        kind: Tpms::Gyroid,
                        cell: [0.2; 3],
                        phase: [0.01, 0.0, 0.0],
                    }),
                    thickness: 0.02,
                },
                ball(0.0, 0.5),
            ]),
        ]
    }

    /// Exact references for the primitives.
    #[test]
    fn primitives_are_their_distances() {
        let mut regs = Vec::new();
        let ball = Tape::compile(&Node::Ball {
            place: Rigid::IDENTITY,
            radius: 0.5,
        });
        assert_eq!(point(&ball, [1.0, 0.0, 0.0], &mut regs), 0.5);
        let bx = Tape::compile(&Node::Box {
            place: Rigid::IDENTITY,
            size: [2.0, 2.0, 2.0],
        });
        assert_eq!(point(&bx, [0.0, 0.0, 0.5], &mut regs), -0.5);
        assert_eq!(point(&bx, [4.0, 5.0, 0.0], &mut regs), 5.0);
        let cyl = Tape::compile(&Node::Cylinder {
            place: Rigid::IDENTITY,
            radius: 1.0,
            height: 2.0,
        });
        assert_eq!(point(&cyl, [0.0, 0.0, 3.0], &mut regs), 2.0);
        assert_eq!(point(&cyl, [0.25, 0.0, 0.0], &mut regs), -0.75);
    }

    /// Over seeded boxes of many sizes, every tree's interval holds the
    /// point values sampled inside, and a decided `Min` or `Max` agrees
    /// with the simplified tape at those points.
    #[test]
    fn intervals_hold_every_sample_and_simplifying_keeps_the_value() {
        let mut seed = 0x6576_616cu64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut pr, mut ir, mut ch) = (Vec::new(), Vec::new(), Vec::new());
        for node in trees() {
            node.check().unwrap();
            let tape = Tape::compile(&node);
            for _ in 0..2000 {
                let w = next() * next();
                let lo = [0, 1, 2].map(|_| next() * 1.4 - 0.7);
                let b = lo.map(|l| Interval::new(l, l + w).unwrap());
                let i = interval(&tape, b, &mut ir, &mut ch);
                let small = tape.simplify(&ch);
                for _ in 0..8 {
                    let q = [0, 1, 2].map(|a| (lo[a] + w * next()).min(b[a].hi()));
                    let v = point(&tape, q, &mut pr);
                    assert!(i.contains(v), "{node:?} {q:?}: {v} not in {i:?}");
                    if let Some(s) = &small {
                        let sv = point(s, q, &mut pr);
                        assert!((sv - v).abs() <= 1e-12, "{node:?} {q:?}: {sv} against {v}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_sign_is_certified_or_left_open() {
        let (mut ir, mut ch) = (Vec::new(), Vec::new());
        let ball = Tape::compile(&Node::Ball {
            place: Rigid::IDENTITY,
            radius: 0.5,
        });
        assert_eq!(sign(&ball, [0.0; 3], &mut ir, &mut ch), Some(true));
        assert_eq!(sign(&ball, [1.0, 0.0, 0.0], &mut ir, &mut ch), Some(false));
        assert_eq!(sign(&ball, [0.5, 0.0, 0.0], &mut ir, &mut ch), None);
        let mut pr = Vec::new();
        let g = gradient(&ball, [0.3, 0.0, 0.0], 1e-6, &mut pr);
        assert!((g[0] - 1.0).abs() < 1e-6 && g[1].abs() < 1e-6);
    }
}
