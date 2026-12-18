//! Seeded and byte-driven node trees, for property tests, benches and
//! the `field` fuzz target (feature `testing`).

use crate::node::{BlendOp, Node, Tpms};
use ryukei::geom::{Rigid, UnitVector3, Vector3};

/// Reads bytes as choices, and zeros once they run out.
pub struct Bytes<'a> {
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub fn byte(&mut self) -> u8 {
        match self.data.split_first() {
            Some((&b, rest)) => {
                self.data = rest;
                b
            }
            None => 0,
        }
    }

    /// A value in `[lo, hi]` from one byte.
    pub fn within(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * f64::from(self.byte()) / 255.0
    }
}

/// A placement within a 20 mm cube, turned about a seeded axis.
fn place(b: &mut Bytes) -> Rigid {
    let t = Vector3::new(
        b.within(-0.01, 0.01),
        b.within(-0.01, 0.01),
        b.within(-0.01, 0.01),
    );
    let axis = [UnitVector3::X, UnitVector3::Y, UnitVector3::Z][usize::from(b.byte() % 3)];
    Rigid::translation(t).then_after(&Rigid::rotation(axis, b.within(0.0, 3.0)))
}

/// A bounded tree of at most `depth` levels from `bytes`: every node of
/// the vocabulary, sizes from a tenth of a millimetre to a centimetre.
pub fn node(bytes: &mut Bytes, depth: u32) -> Node {
    let leaf = depth == 0;
    let k = bytes.byte() % if leaf { 5 } else { 13 };
    // A leaf's fifth choice is the distance an inner node's thirteenth is.
    let k = if leaf && k == 4 { 12 } else { k };
    match k {
        0 => Node::Ball {
            place: place(bytes),
            radius: bytes.within(1e-3, 1e-2),
        },
        1 => Node::Box {
            place: place(bytes),
            size: [
                bytes.within(2e-3, 2e-2),
                bytes.within(2e-3, 2e-2),
                bytes.within(2e-3, 2e-2),
            ],
        },
        2 => Node::Cylinder {
            place: place(bytes),
            radius: bytes.within(1e-3, 1e-2),
            height: bytes.within(2e-3, 2e-2),
        },
        3 => Node::Intersect(vec![
            Node::Sheet {
                of: Box::new(Node::Tpms {
                    kind: [Tpms::Gyroid, Tpms::SchwarzP, Tpms::Diamond]
                        [usize::from(bytes.byte() % 3)],
                    cell: [bytes.within(3e-3, 1e-2); 3],
                    phase: [bytes.within(0.0, 1e-3), 0.0, 0.0],
                }),
                thickness: bytes.within(2e-4, 1e-3),
            },
            Node::Ball {
                place: place(bytes),
                radius: bytes.within(4e-3, 1e-2),
            },
        ]),
        4 => Node::Union(vec![node(bytes, depth - 1), node(bytes, depth - 1)]),
        5 => Node::Intersect(vec![node(bytes, depth - 1), node(bytes, depth - 1)]),
        6 => Node::Subtract {
            from: Box::new(node(bytes, depth - 1)),
            minus: Box::new(node(bytes, depth - 1)),
        },
        7 => Node::Blend {
            of: [
                Box::new(node(bytes, depth - 1)),
                Box::new(node(bytes, depth - 1)),
            ],
            radius: bytes.within(1e-4, 3e-3),
            op: [BlendOp::Union, BlendOp::Intersect, BlendOp::Subtract]
                [usize::from(bytes.byte() % 3)],
        },
        8 => Node::Offset {
            of: Box::new(node(bytes, depth - 1)),
            by: bytes.within(-1e-3, 1e-3),
        },
        9 => Node::Shell {
            of: Box::new(node(bytes, depth - 1)),
            thickness: bytes.within(3e-4, 2e-3),
        },
        10 => Node::Solid {
            of: Box::new(node(bytes, depth - 1)),
            level: bytes.within(-5e-4, 5e-4),
        },
        12 => {
            let seed = u64::from(bytes.byte());
            let signed = bytes.byte().is_multiple_of(2);
            Node::Distance {
                source: block_source(seed).1,
                signed,
            }
        }
        _ => Node::Sheet {
            of: Box::new(node(bytes, depth - 1)),
            thickness: bytes.within(3e-4, 2e-3),
        },
    }
}

/// The tree seeded by `seed`, at most `depth` levels.
pub fn seeded(seed: u64, depth: u32) -> Node {
    let mut s = seed | 1;
    let data: Vec<u8> = (0..256)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 32) as u8
        })
        .collect();
    node(&mut Bytes::new(&data), depth)
}

/// The gate's infill in miniature: a 12 mm box shelled 1 mm, filled with
/// a gyroid sheet of 4 mm cells and 0.4 mm walls reaching halfway into
/// the shell, a 2 mm keep-out ball cut from it. Benches and goldens use
/// it.
pub fn infill_cube() -> Node {
    let cube = Node::Box {
        place: Rigid::IDENTITY,
        size: [0.012; 3],
    };
    let shell = Node::Shell {
        of: Box::new(cube.clone()),
        thickness: 0.001,
    };
    let infill = Node::Subtract {
        from: Box::new(Node::Intersect(vec![
            Node::Sheet {
                of: Box::new(Node::Tpms {
                    kind: Tpms::Gyroid,
                    cell: [0.004; 3],
                    phase: [0.0; 3],
                }),
                thickness: 4e-4,
            },
            Node::Offset {
                of: Box::new(cube),
                by: -5e-4,
            },
        ])),
        minus: Box::new(Node::Ball {
            place: Rigid::translation(Vector3::new(0.003, 0.003, 0.0)),
            radius: 0.002,
        }),
    };
    Node::Union(vec![shell, infill])
}

/// A seeded ryukei block (5 to 15 mm a side, turned about z), its source
/// meshed at a seeded chord (0.01 to 0.1 mm), and that chord: the closed
/// mesh a seeded `distance` measures to.
pub fn block_source(
    seed: u64,
) -> (
    ryukei::topo::Body,
    std::sync::Arc<crate::distance::Source>,
    f64,
) {
    let mut bytes = seed.to_le_bytes().to_vec();
    bytes.extend((seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)).to_le_bytes());
    let mut b = Bytes::new(&bytes);
    let size = [0, 1, 2].map(|_| b.within(5e-3, 1.5e-2));
    let turn = Rigid::rotation(UnitVector3::Z, b.within(0.0, 1.5));
    let at = Rigid::translation(Vector3::new(-size[0] / 2.0, -size[1] / 2.0, -size[2] / 2.0));
    let (body, _) = ryukei::primitive::block(
        ryukei::name::OpKey(u128::from(seed) + 1),
        size[0],
        size[1],
        size[2],
        &at.then_after(&turn),
    )
    .expect("a seeded block");
    let chord = b.within(1e-5, 1e-4);
    let m = ryukei::mesh::tessellate(
        &body,
        &ryukei::mesh::MeshParams::new(chord, 15f64.to_radians()),
    )
    .expect("a block meshes");
    let tris = m
        .welded_triangles()
        .map(|t| t.map(|i| m.positions[i as usize]))
        .collect();
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    let source = crate::distance::Source::new(tris, true, chord, key).expect("a block's mesh");
    (body, std::sync::Arc::new(source), chord)
}

/// The gate's tree (design 1480, "The gate") at a tenth of its size: a
/// 6 x 4 x 2 mm block 0.06 mm in, filled with a 0.8 mm gyroid of 0.06 mm
/// walls, kept 0.2 mm off two 0.6 mm bosses.
pub fn infill_bracket_miniature() -> Node {
    let block = Node::Box {
        place: Rigid::IDENTITY,
        size: [6e-3, 4e-3, 2e-3],
    };
    let boss = |x: f64| Node::Cylinder {
        place: Rigid::translation(Vector3::new(x, 0.0, 0.0)),
        radius: 6e-4,
        height: 2e-3,
    };
    Node::Subtract {
        from: Box::new(Node::Intersect(vec![
            Node::Sheet {
                of: Box::new(Node::Tpms {
                    kind: Tpms::Gyroid,
                    cell: [8e-4; 3],
                    phase: [0.0; 3],
                }),
                thickness: 6e-5,
            },
            Node::Offset {
                of: Box::new(block),
                by: -6e-5,
            },
        ])),
        minus: Box::new(Node::Offset {
            of: Box::new(Node::Union(vec![boss(-1.5e-3), boss(1.5e-3)])),
            by: 2e-4,
        }),
    }
}
