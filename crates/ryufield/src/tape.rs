//! A compiled field: a deduplicated straight-line program over f64
//! registers (design 1480, "The evaluator"). Op `i` writes register `i`;
//! the last op is the field. Flat arrays, no pointers: cheap to clone,
//! hash and share.

use crate::node::{BlendOp, Node, Tpms};
use ryukei::geom::Rigid;
use std::collections::HashMap;

/// One operation. Arguments are earlier registers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    X,
    Y,
    Z,
    Const(f64),
    Add(u32, u32),
    Sub(u32, u32),
    Mul(u32, u32),
    /// `a + c`.
    AddC(u32, f64),
    /// `a * c`.
    MulC(u32, f64),
    Neg(u32),
    Abs(u32),
    Square(u32),
    Sqrt(u32),
    Min(u32, u32),
    Max(u32, u32),
    /// A TPMS's normalised level function of the registers `x`, `y`, `z`
    /// (already shifted by the phase), with wave numbers `k` (`2π / cell`)
    /// and clamped to `±limit` (see [`crate::Node::Tpms`]).
    Tpms {
        kind: Tpms,
        x: u32,
        y: u32,
        z: u32,
        k: [f64; 3],
        limit: f64,
    },
    /// The distance to `sources[src]` of the point `(x, y, z)`.
    Distance {
        x: u32,
        y: u32,
        z: u32,
        src: u32,
        side: crate::distance::Side,
    },
}

impl Op {
    /// The registers it reads.
    pub fn args(&self) -> impl Iterator<Item = u32> {
        let (a, b, c) = match *self {
            Op::X | Op::Y | Op::Z | Op::Const(_) => (None, None, None),
            Op::Add(a, b) | Op::Sub(a, b) | Op::Mul(a, b) | Op::Min(a, b) | Op::Max(a, b) => {
                (Some(a), Some(b), None)
            }
            Op::AddC(a, _)
            | Op::MulC(a, _)
            | Op::Neg(a)
            | Op::Abs(a)
            | Op::Square(a)
            | Op::Sqrt(a) => (Some(a), None, None),
            Op::Tpms { x, y, z, .. } | Op::Distance { x, y, z, .. } => (Some(x), Some(y), Some(z)),
        };
        [a, b, c].into_iter().flatten()
    }

    /// The same op reading `map(r)` for each register `r` it reads.
    fn remapped(&self, map: impl Fn(u32) -> u32) -> Self {
        match *self {
            Op::Add(a, b) => Op::Add(map(a), map(b)),
            Op::Sub(a, b) => Op::Sub(map(a), map(b)),
            Op::Mul(a, b) => Op::Mul(map(a), map(b)),
            Op::Min(a, b) => Op::Min(map(a), map(b)),
            Op::Max(a, b) => Op::Max(map(a), map(b)),
            Op::AddC(a, c) => Op::AddC(map(a), c),
            Op::MulC(a, c) => Op::MulC(map(a), c),
            Op::Neg(a) => Op::Neg(map(a)),
            Op::Abs(a) => Op::Abs(map(a)),
            Op::Square(a) => Op::Square(map(a)),
            Op::Sqrt(a) => Op::Sqrt(map(a)),
            Op::Tpms {
                kind,
                x,
                y,
                z,
                k,
                limit,
            } => Op::Tpms {
                kind,
                x: map(x),
                y: map(y),
                z: map(z),
                k,
                limit,
            },
            Op::Distance { x, y, z, src, side } => Op::Distance {
                x: map(x),
                y: map(y),
                z: map(z),
                src,
                side,
            },
            other => other,
        }
    }

    /// Its exact bytes: a tag, its registers and its constants' bits.
    fn write(&self, out: &mut Vec<u8>) {
        let tag: u8 = match self {
            Op::X => 0,
            Op::Y => 1,
            Op::Z => 2,
            Op::Const(_) => 3,
            Op::Add(..) => 4,
            Op::Sub(..) => 5,
            Op::Mul(..) => 6,
            Op::AddC(..) => 7,
            Op::MulC(..) => 8,
            Op::Neg(_) => 9,
            Op::Abs(_) => 10,
            Op::Square(_) => 11,
            Op::Sqrt(_) => 12,
            Op::Min(..) => 13,
            Op::Max(..) => 14,
            Op::Tpms { kind, .. } => match kind {
                Tpms::Gyroid => 15,
                Tpms::SchwarzP => 16,
                Tpms::Diamond => 17,
            },
            Op::Distance { side, .. } => 18 + *side as u8,
        };
        out.push(tag);
        for a in self.args() {
            out.extend_from_slice(&a.to_le_bytes());
        }
        let consts: Vec<f64> = match *self {
            Op::Const(c) | Op::AddC(_, c) | Op::MulC(_, c) => vec![c],
            Op::Tpms { k, limit, .. } => vec![k[0], k[1], k[2], limit],
            _ => vec![],
        };
        for c in consts {
            out.extend_from_slice(&c.to_bits().to_le_bytes());
        }
        if let Op::Distance { src, .. } = self {
            out.extend_from_slice(&src.to_le_bytes());
        }
    }
}

/// Which argument of a `Min` or `Max` wins over a whole cell, from that
/// cell's intervals: the other can be dropped below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Both,
    First,
    Second,
    /// A signed distance whose side the cell proved: below it the op is
    /// that side's.
    Side(crate::distance::Side),
}

/// A straight-line program; its output is the last register.
#[derive(Clone, Debug, PartialEq)]
pub struct Tape {
    ops: Vec<Op>,
    sources: Vec<std::sync::Arc<crate::distance::Source>>,
}

impl Tape {
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    /// The source op `Distance { src, .. }` reads.
    pub fn source(&self, src: u32) -> &crate::distance::Source {
        &self.sources[src as usize]
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// The tape's exact bytes: what a cache keys a field by.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.ops.len() * 12);
        out.extend_from_slice(b"ryufield.tape.1\n");
        for op in &self.ops {
            op.write(&mut out);
        }
        for src in &self.sources {
            out.extend_from_slice(src.key());
        }
        out
    }

    /// `node`'s field, compiled. The node must have passed
    /// [`Node::check`].
    pub fn compile(node: &Node) -> Self {
        let mut b = Builder::default();
        b.node(node);
        Tape {
            ops: b.ops,
            sources: b.sources,
        }
    }

    /// `max(node, box)`: `node` clipped by the box `[min, max]`, whose
    /// field is the box's exact distance.
    pub fn compile_clipped(node: &Node, min: [f64; 3], max: [f64; 3]) -> Self {
        let mut b = Builder::default();
        let f = b.node(node);
        let x = b.push(Op::X);
        let y = b.push(Op::Y);
        let z = b.push(Op::Z);
        let mid = [0, 1, 2].map(|a| min[a] + (max[a] - min[a]) / 2.0);
        let half = [0, 1, 2].map(|a| (max[a] - min[a]) / 2.0);
        let local = [
            b.push(Op::AddC(x, -mid[0])),
            b.push(Op::AddC(y, -mid[1])),
            b.push(Op::AddC(z, -mid[2])),
        ];
        let clip = b.box_field(local, half);
        b.push(Op::Max(f, clip));
        Tape {
            ops: b.ops,
            sources: b.sources,
        }
    }

    /// The tape with each decided `Min` and `Max` replaced by its winner
    /// and everything no longer read dropped. `choices[i]` is op `i`'s.
    /// `None` when nothing was decided (keep sharing this tape).
    pub fn simplify(&self, choices: &[Choice]) -> Option<Self> {
        if choices.iter().all(|c| *c == Choice::Both) {
            return None;
        }
        let n = self.ops.len();
        // alias[i]: the register op i's value comes from.
        let mut alias: Vec<u32> = (0..n as u32).collect();
        for (i, op) in self.ops.iter().enumerate() {
            let pick = match (op, choices[i]) {
                (Op::Min(a, _) | Op::Max(a, _), Choice::First) => Some(*a),
                (Op::Min(_, b) | Op::Max(_, b), Choice::Second) => Some(*b),
                _ => None,
            };
            if let Some(r) = pick {
                alias[i] = alias[r as usize];
            }
        }
        let mut live = vec![false; n];
        live[alias[n - 1] as usize] = true;
        for i in (0..n).rev() {
            if live[i] && alias[i] == i as u32 {
                for a in self.ops[i].args() {
                    live[alias[a as usize] as usize] = true;
                }
            }
        }
        let mut new_index = vec![u32::MAX; n];
        let mut ops = Vec::new();
        for i in 0..n {
            if live[i] && alias[i] == i as u32 {
                new_index[i] = ops.len() as u32;
                let mut op = self.ops[i].remapped(|r| new_index[alias[r as usize] as usize]);
                if let (Op::Distance { side, .. }, Choice::Side(s)) = (&mut op, choices[i]) {
                    *side = s;
                }
                ops.push(op);
            }
        }
        // The output must be last: it is, unless it aliases an earlier op.
        let out = new_index[alias[n - 1] as usize];
        if out as usize != ops.len() - 1 {
            ops.push(Op::AddC(out, 0.0));
        }
        Some(Tape {
            ops,
            sources: self.sources.clone(),
        })
    }
}

/// Builds a tape, deduplicating ops by their exact bits.
#[derive(Default)]
struct Builder {
    ops: Vec<Op>,
    seen: HashMap<Vec<u8>, u32>,
    sources: Vec<std::sync::Arc<crate::distance::Source>>,
}

impl Builder {
    fn push(&mut self, op: Op) -> u32 {
        let mut key = Vec::with_capacity(24);
        op.write(&mut key);
        if let Some(&r) = self.seen.get(&key) {
            return r;
        }
        let r = self.ops.len() as u32;
        self.ops.push(op);
        self.seen.insert(key, r);
        r
    }

    /// `place`'s local coordinates of the world point `(X, Y, Z)`.
    fn local(&mut self, place: &Rigid) -> [u32; 3] {
        let inv = place.inverse();
        let m = inv.rotation_matrix();
        let t = inv.translation_part();
        let t = [t.x, t.y, t.z];
        let xyz = [self.push(Op::X), self.push(Op::Y), self.push(Op::Z)];
        [0, 1, 2].map(|row| {
            let mut acc: Option<u32> = None;
            for (col, &r) in xyz.iter().enumerate() {
                let c = m[row][col];
                if c == 0.0 {
                    continue;
                }
                let term = if c == 1.0 {
                    r
                } else {
                    self.push(Op::MulC(r, c))
                };
                acc = Some(match acc {
                    None => term,
                    Some(a) => self.push(Op::Add(a, term)),
                });
            }
            let acc = acc.unwrap_or_else(|| self.push(Op::Const(0.0)));
            if t[row] == 0.0 {
                acc
            } else {
                self.push(Op::AddC(acc, t[row]))
            }
        })
    }

    /// The exact distance to the box `[-h, h]` of local coordinates `p`.
    fn box_field(&mut self, p: [u32; 3], h: [f64; 3]) -> u32 {
        let zero = self.push(Op::Const(0.0));
        let q = [0, 1, 2].map(|a| {
            let ab = self.push(Op::Abs(p[a]));
            self.push(Op::AddC(ab, -h[a]))
        });
        let out = q.map(|qa| {
            let m = self.push(Op::Max(qa, zero));
            self.push(Op::Square(m))
        });
        let s = self.push(Op::Add(out[0], out[1]));
        let s = self.push(Op::Add(s, out[2]));
        let outside = self.push(Op::Sqrt(s));
        let m = self.push(Op::Max(q[1], q[2]));
        let m = self.push(Op::Max(q[0], m));
        let inside = self.push(Op::Min(m, zero));
        self.push(Op::Add(outside, inside))
    }

    /// The quadratic smooth minimum of `a` and `b` over `k`:
    /// `min(a, b) - k h² / 4`, `h = max(k - |a - b|, 0) / k`.
    fn smooth_min(&mut self, a: u32, b: u32, k: f64) -> u32 {
        let d = self.push(Op::Sub(a, b));
        let d = self.push(Op::Abs(d));
        let d = self.push(Op::Neg(d));
        let d = self.push(Op::AddC(d, k));
        let zero = self.push(Op::Const(0.0));
        let h = self.push(Op::Max(d, zero));
        let h = self.push(Op::MulC(h, 1.0 / k));
        let h2 = self.push(Op::Square(h));
        let corr = self.push(Op::MulC(h2, k / 4.0));
        let m = self.push(Op::Min(a, b));
        self.push(Op::Sub(m, corr))
    }

    fn node(&mut self, node: &Node) -> u32 {
        match node {
            Node::Tpms { kind, cell, phase } => {
                let xyz = [self.push(Op::X), self.push(Op::Y), self.push(Op::Z)];
                let s = [0, 1, 2].map(|a| {
                    if phase[a] == 0.0 {
                        xyz[a]
                    } else {
                        self.push(Op::AddC(xyz[a], -phase[a]))
                    }
                });
                let k = cell.map(|c| core::f64::consts::TAU / c);
                let limit = cell[0].max(cell[1]).max(cell[2]);
                self.push(Op::Tpms {
                    kind: *kind,
                    x: s[0],
                    y: s[1],
                    z: s[2],
                    k,
                    limit,
                })
            }
            Node::Sheet { of, thickness } => {
                let f = self.node(of);
                let a = self.push(Op::Abs(f));
                self.push(Op::AddC(a, -thickness / 2.0))
            }
            Node::Solid { of, level } => {
                let f = self.node(of);
                self.push(Op::AddC(f, -level))
            }
            Node::Box { place, size } => {
                let p = self.local(place);
                self.box_field(p, size.map(|s| s / 2.0))
            }
            Node::Ball { place, radius } => {
                let p = self.local(place);
                let s = p.map(|r| self.push(Op::Square(r)));
                let a = self.push(Op::Add(s[0], s[1]));
                let a = self.push(Op::Add(a, s[2]));
                let r = self.push(Op::Sqrt(a));
                self.push(Op::AddC(r, -radius))
            }
            Node::Cylinder {
                place,
                radius,
                height,
            } => {
                let p = self.local(place);
                let sx = self.push(Op::Square(p[0]));
                let sy = self.push(Op::Square(p[1]));
                let s = self.push(Op::Add(sx, sy));
                let r = self.push(Op::Sqrt(s));
                let dr = self.push(Op::AddC(r, -radius));
                let az = self.push(Op::Abs(p[2]));
                let dz = self.push(Op::AddC(az, -height / 2.0));
                let zero = self.push(Op::Const(0.0));
                let or = self.push(Op::Max(dr, zero));
                let oz = self.push(Op::Max(dz, zero));
                let or = self.push(Op::Square(or));
                let oz = self.push(Op::Square(oz));
                let o = self.push(Op::Add(or, oz));
                let outside = self.push(Op::Sqrt(o));
                let m = self.push(Op::Max(dr, dz));
                let inside = self.push(Op::Min(m, zero));
                self.push(Op::Add(outside, inside))
            }
            Node::HalfSpace { place } => self.local(place)[2],
            Node::Distance { source, signed } => {
                let src = match self.sources.iter().position(|s| s.key() == source.key()) {
                    Some(k) => k as u32,
                    None => {
                        self.sources.push(std::sync::Arc::clone(source));
                        (self.sources.len() - 1) as u32
                    }
                };
                let (x, y, z) = (self.push(Op::X), self.push(Op::Y), self.push(Op::Z));
                let side = if *signed {
                    crate::distance::Side::Signed
                } else {
                    crate::distance::Side::Unsigned
                };
                self.push(Op::Distance { x, y, z, src, side })
            }
            Node::Union(of) => {
                let mut acc = self.node(&of[0]);
                for n in &of[1..] {
                    let f = self.node(n);
                    acc = self.push(Op::Min(acc, f));
                }
                acc
            }
            Node::Intersect(of) => {
                let mut acc = self.node(&of[0]);
                for n in &of[1..] {
                    let f = self.node(n);
                    acc = self.push(Op::Max(acc, f));
                }
                acc
            }
            Node::Subtract { from, minus } => {
                let a = self.node(from);
                let b = self.node(minus);
                let nb = self.push(Op::Neg(b));
                self.push(Op::Max(a, nb))
            }
            Node::Blend { of, radius, op } => {
                let a = self.node(&of[0]);
                let b = self.node(&of[1]);
                match op {
                    BlendOp::Union => self.smooth_min(a, b, *radius),
                    BlendOp::Intersect => {
                        let na = self.push(Op::Neg(a));
                        let nb = self.push(Op::Neg(b));
                        let m = self.smooth_min(na, nb, *radius);
                        self.push(Op::Neg(m))
                    }
                    BlendOp::Subtract => {
                        let na = self.push(Op::Neg(a));
                        let m = self.smooth_min(na, b, *radius);
                        self.push(Op::Neg(m))
                    }
                }
            }
            Node::Offset { of, by } => {
                let f = self.node(of);
                self.push(Op::AddC(f, -by))
            }
            Node::Shell { of, thickness } => {
                let f = self.node(of);
                let n = self.push(Op::Neg(f));
                let inner = self.push(Op::AddC(n, -thickness));
                self.push(Op::Max(f, inner))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryukei::geom::Vector3;

    #[test]
    fn a_distance_compiles_once_and_keeps_a_proved_side() {
        use crate::distance::{Side, tests::cube_source};
        let s = std::sync::Arc::new(cube_source([0.0; 3], 1.0, true));
        let d = || Node::Distance {
            source: std::sync::Arc::clone(&s),
            signed: true,
        };
        let t = Tape::compile(&Node::Union(vec![d(), d()]));
        // X, Y, Z, one distance and the union's `Min` of it with itself:
        // the two distances are one op, sharing one source.
        assert_eq!(t.len(), 5);
        assert_eq!(t.sources.len(), 1);
        let one = Tape::compile(&d());
        assert_eq!(one.len(), 4);
        assert_eq!(t.ops()[..4], one.ops()[..]);
        let mut choices = vec![Choice::Both; t.len()];
        choices[3] = Choice::Side(Side::Inside);
        let small = t.simplify(&choices).unwrap();
        assert!(matches!(
            small.ops()[3],
            Op::Distance {
                side: Side::Inside,
                ..
            }
        ));
        assert_ne!(small.bytes(), t.bytes());
    }

    fn ball(x: f64) -> Node {
        Node::Ball {
            place: Rigid::translation(Vector3::new(x, 0.0, 0.0)),
            radius: 1.0,
        }
    }

    #[test]
    fn shared_subtrees_compile_once() {
        let t = Tape::compile(&Node::Union(vec![ball(0.0), ball(0.0)]));
        // X, Y, Z, three squares, two adds, sqrt, the radius, and the min.
        assert_eq!(t.len(), 11);
        let u = Tape::compile(&Node::Union(vec![ball(0.0), ball(2.0)]));
        assert!(u.len() > t.len());
        assert_ne!(t.bytes(), u.bytes());
        assert_eq!(
            u.bytes(),
            Tape::compile(&Node::Union(vec![ball(0.0), ball(2.0)])).bytes()
        );
    }

    #[test]
    fn simplifying_drops_the_loser_and_what_only_it_read() {
        let t = Tape::compile(&Node::Union(vec![ball(0.0), ball(5.0)]));
        let mut choices = vec![Choice::Both; t.len()];
        *choices.last_mut().unwrap() = Choice::First;
        let s = t.simplify(&choices).unwrap();
        assert_eq!(s, Tape::compile(&ball(0.0)));
        assert!(t.simplify(&vec![Choice::Both; t.len()]).is_none());
    }
}
