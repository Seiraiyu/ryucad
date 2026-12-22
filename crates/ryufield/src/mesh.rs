//! The mesher (design 1480, "Meshing", question 2051): marching
//! tetrahedra over the octree's mixed leaves.
//!
//! Each leaf cube splits into the six Kuhn tetrahedra about its main
//! diagonal, the same way in every cube, so neighbours share faces. A
//! tetrahedron's sign pattern has no ambiguous case, and every corner's
//! sign comes from [`Field::corner_sign`], a function of the corner
//! alone, so the triangles close up into an oriented, manifold surface.
//! A vertex sits on a tetrahedron edge whose ends differ in sign, found
//! by bisection whose bracket ends carry certified signs, so a true
//! surface point lies within its final bracket. Vertices are numbered by
//! their edge's key, in order, and triangles follow the leaves' Morton
//! order: the same bits on one thread or many.

use crate::eval;
use crate::octree::{Classified, Field};
use rayon::prelude::*;
use ryukei::geom::{Point2, Point3, UnitVector3, Vector3};
use ryukei::interval::Interval;
use ryukei::mesh::{BodyMesh, Corner};
use ryukei::work::Work;
use std::collections::BTreeMap;

use crate::error::FieldError;

/// Bisection steps along a tetrahedron edge: the bracket ends at 1/65536
/// of the edge.
const BISECTIONS: u32 = 16;

/// A vertex is kept this fraction of its edge from either end, so no two
/// edges' vertices coincide and no triangle is a point.
const END_GAP: f64 = 1.0 / 1024.0;

/// The six Kuhn tetrahedra of a cube, by cube corner (bit 0 x, bit 1 y,
/// bit 2 z): `0`, one axis, two axes, `7`.
const KUHN: [[u8; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 1, 5, 7],
    [0, 2, 3, 7],
    [0, 2, 6, 7],
    [0, 4, 5, 7],
    [0, 4, 6, 7],
];

/// A closed, oriented triangle mesh of a field body, in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldMesh {
    pub positions: Vec<[f64; 3]>,
    /// Counterclockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// Mixed leaves with no sign change among their corners, none beside
    /// them either, that [`Field::confirm`] couldn't prove empty or full:
    /// a feature smaller than the resolution, away from the rest of the
    /// surface, may hide there (a bubble, a thin wall's gap). Reported,
    /// never hidden: their leaf coordinates in Morton order, whose boxes
    /// are [`Field::leaf_box`].
    pub hidden: Vec<[u32; 3]>,
    /// Corners whose sign neither rounding nor a proven cell could
    /// decide: points within rounding of the surface, taken as outside.
    /// Vertices beside them are left out of `vertex_error`.
    pub uncertain: u64,
    /// The largest distance from a vertex to a true surface point over
    /// the vertices whose bracket ends are certified: the bracket and
    /// the end gap.
    pub vertex_error: f64,
}

/// Bits a key gives each axis of a leaf-grid point. Corners reach
/// `2^MAX_DEPTH` (the far side of the last leaf), so they need
/// `MAX_DEPTH + 1` bits; this fails to compile if the two drift apart.
const AXIS_BITS: u32 = 21;
const AXIS_MASK: u128 = (1 << AXIS_BITS) - 1;
const _: () = assert!(
    crate::octree::MAX_DEPTH < AXIS_BITS,
    "a key's axis must hold every corner of the deepest octree"
);

/// A tetrahedron edge: its lower end in leaf units and the step to its
/// upper end (bits x, y, z), packed x highest so keys sort in a fixed
/// order. Three axes and the step are 66 bits, hence a `u128`; every key
/// that fitted the earlier `u64` has the same value and order.
fn edge_key(lower: [u32; 3], step: u8) -> u128 {
    (u128::from(lower[0]) << (3 + 2 * AXIS_BITS))
        | (u128::from(lower[1]) << (3 + AXIS_BITS))
        | (u128::from(lower[2]) << 3)
        | u128::from(step)
}

/// The lower end and step of an edge key.
fn edge_unpack(k: u128) -> ([u32; 3], u8) {
    (
        [
            ((k >> (3 + 2 * AXIS_BITS)) & AXIS_MASK) as u32,
            ((k >> (3 + AXIS_BITS)) & AXIS_MASK) as u32,
            ((k >> 3) & AXIS_MASK) as u32,
        ],
        (k & 7) as u8,
    )
}

/// A leaf-grid point, packed x highest: three axes are 63 bits.
fn corner_key(p: [u32; 3]) -> u64 {
    (u64::from(p[0]) << (2 * AXIS_BITS)) | (u64::from(p[1]) << AXIS_BITS) | u64::from(p[2])
}

fn corner_unpack(k: u64) -> [u32; 3] {
    let m = AXIS_MASK as u64;
    [
        ((k >> (2 * AXIS_BITS)) & m) as u32,
        ((k >> AXIS_BITS) & m) as u32,
        (k & m) as u32,
    ]
}

fn offset(c: u8) -> [u32; 3] {
    [
        u32::from(c & 1),
        u32::from((c >> 1) & 1),
        u32::from((c >> 2) & 1),
    ]
}

/// Whether a permutation of four is odd, by its inversions.
fn odd(p: [usize; 4]) -> bool {
    let mut n = 0;
    for i in 0..4 {
        for j in i + 1..4 {
            if p[i] > p[j] {
                n += 1;
            }
        }
    }
    n % 2 == 1
}

/// The triangles of one tetrahedron `t` (cube corners, positively
/// oriented) with corner signs `inside`, as pairs of tetrahedron corner
/// indices naming edges, each counterclockwise seen from outside.
fn tet_triangles(inside: [bool; 4], out: &mut Vec<[(usize, usize); 3]>) {
    // Fixed arrays, not vectors: a tetrahedron of six for every leaf
    // (#1849).
    let (mut ins, mut outs) = ([0usize; 4], [0usize; 4]);
    let (mut n_in, mut n_out) = (0, 0);
    for (i, &is_in) in inside.iter().enumerate() {
        if is_in {
            ins[n_in] = i;
            n_in += 1;
        } else {
            outs[n_out] = i;
            n_out += 1;
        }
    }
    match n_in {
        1 | 3 => {
            // The lone corner: inside for one, outside for three.
            let lone = if n_in == 1 { ins[0] } else { outs[0] };
            let mut rest = [0usize; 3];
            for (k, i) in (0..4).filter(|&i| i != lone).enumerate() {
                rest[k] = i;
            }
            if odd([lone, rest[0], rest[1], rest[2]]) {
                rest.swap(1, 2);
            }
            // Facing away from the lone corner: outward when it is inside.
            let mut tri = [(lone, rest[0]), (lone, rest[1]), (lone, rest[2])];
            if n_in == 3 {
                tri.swap(1, 2);
            }
            out.push(tri);
        }
        2 => {
            let (i1, i2) = (ins[0], ins[1]);
            let (mut o1, mut o2) = (outs[0], outs[1]);
            if odd([i1, i2, o1, o2]) {
                core::mem::swap(&mut o1, &mut o2);
            }
            let (a, b, c, d) = ((i1, o1), (i1, o2), (i2, o2), (i2, o1));
            out.push([a, b, c]);
            out.push([a, c, d]);
        }
        _ => {}
    }
}

/// The Kuhn tetrahedra with their corners ordered positively.
fn oriented_kuhn() -> [[u8; 4]; 6] {
    KUHN.map(|t| {
        let p = t.map(|c| offset(c).map(f64::from));
        let d = |i: usize| [p[i][0] - p[0][0], p[i][1] - p[0][1], p[i][2] - p[0][2]];
        let (a, b, c) = (d(1), d(2), d(3));
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        if det > 0.0 {
            t
        } else {
            [t[0], t[2], t[1], t[3]]
        }
    })
}

impl Field {
    /// The mesh of a classification: closed, oriented and manifold.
    pub fn mesh(&self, c: &Classified, work: &Work) -> Result<FieldMesh, FieldError> {
        let kuhn = oriented_kuhn();
        // Every mixed leaf's corners, once each, with the leaf of least
        // index holding it: its tape gives the corner's bits. The leaf is
        // packed under the key, so the sort's memory is a key's alone.
        let mut cl: Vec<u128> = c
            .leaves
            .par_iter()
            .enumerate()
            .flat_map_iter(|(i, l)| {
                (0..8u8).map(move |k| {
                    let key = corner_key([0, 1, 2].map(|a| l[a] + offset(k)[a]));
                    (u128::from(key) << 32) | i as u128
                })
            })
            .collect();
        cl.par_sort_unstable();
        cl.dedup_by_key(|x| *x >> 32);
        let corners: Vec<u64> = cl.iter().map(|x| (*x >> 32) as u64).collect();
        let signs: Vec<(bool, bool)> = cl
            .par_iter()
            .map_init(
                || (Vec::new(), Vec::new()),
                |(r, ch), &x| {
                    let leaf = (x & 0xffff_ffff) as usize;
                    self.corner_sign(&c.tapes[leaf], corner_unpack((x >> 32) as u64), r, ch)
                },
            )
            .collect();
        if work.cancelled() {
            return Err(FieldError::Cancelled);
        }
        let sign_of = |p: [u32; 3]| {
            signs[corners
                .binary_search(&corner_key(p))
                .expect("a leaf corner")]
        };
        // Each leaf's triangles as edge keys, in leaf order.
        let per_leaf: Vec<(Vec<[u128; 3]>, bool)> = c
            .leaves
            .par_iter()
            .map(|l| {
                let at = |k: u8| [0, 1, 2].map(|a| l[a] + offset(k)[a]);
                let s: [bool; 8] = core::array::from_fn(|k| sign_of(at(k as u8)).0);
                let mut tris = Vec::new();
                let mut local = Vec::new();
                for t in &kuhn {
                    local.clear();
                    tet_triangles(t.map(|k| s[k as usize]), &mut local);
                    for tri in &local {
                        tris.push(tri.map(|(i, j)| {
                            let (lo, hi) = if t[i] & !t[j] == 0 {
                                (t[i], t[j])
                            } else {
                                (t[j], t[i])
                            };
                            edge_key(at(lo), hi ^ lo)
                        }));
                    }
                }
                let changes = s.iter().any(|&x| x) && s.iter().any(|&x| !x);
                (tris, changes)
            })
            .collect();
        // A leaf whose corners agree shows no surface. Beside a leaf that
        // does, whatever it holds is within two leaves of the mesh; with
        // none beside it, it is hidden unless splitting it proves it
        // holds no surface at all.
        let changing: Vec<u64> = c
            .leaves
            .iter()
            .zip(&per_leaf)
            .filter(|(_, (_, ch))| *ch)
            .map(|(l, _)| corner_key(*l))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let beside_change = |l: [u32; 3]| {
            (0..27u32).any(|k| {
                let n = [k % 3, (k / 3) % 3, k / 9];
                let q = [0, 1, 2].map(|a| i64::from(l[a]) + i64::from(n[a]) - 1);
                q.iter().all(|&x| x >= 0)
                    && changing
                        .binary_search(&corner_key(q.map(|x| x as u32)))
                        .is_ok()
            })
        };
        let hidden = c
            .leaves
            .par_iter()
            .zip(&per_leaf)
            .map_init(
                || (Vec::new(), Vec::new()),
                |(r, ch), (l, (_, changes))| {
                    let quiet =
                        !*changes && !beside_change(*l) && !self.confirm(*l, sign_of(*l).0, r, ch);
                    quiet.then_some(*l)
                },
            )
            .flatten()
            .collect::<Vec<_>>();
        let uncertain = signs.iter().filter(|(_, certified)| !certified).count() as u64;
        // Each edge with its leaf of least index, packed as the corners
        // are: an edge's key is 66 bits.
        let mut kl: Vec<u128> = per_leaf
            .par_iter()
            .enumerate()
            .flat_map_iter(|(i, (t, _))| {
                t.iter().flatten().map(move |&k| {
                    debug_assert!(k < 1 << 96, "an edge key of 66 bits");
                    (k << 32) | i as u128
                })
            })
            .collect();
        kl.par_sort_unstable();
        kl.dedup_by_key(|x| *x >> 32);
        let keys: Vec<u128> = kl.iter().map(|x| *x >> 32).collect();
        if work.cancelled() {
            return Err(FieldError::Cancelled);
        }
        let placed: Vec<([f64; 3], f64)> = kl
            .par_iter()
            .map_init(
                || (Vec::new(), Vec::new(), Vec::new()),
                |(r, ch, regs), &x| {
                    let li = (x & 0xffff_ffff) as usize;
                    let (lower, step) = edge_unpack(x >> 32);
                    let upper = [0, 1, 2].map(|a| lower[a] + offset(step)[a]);
                    let (inside_lower, cert_lower) = sign_of(lower);
                    let certified = cert_lower && sign_of(upper).1;
                    self.vertex(
                        &c.tapes[li],
                        lower,
                        upper,
                        inside_lower,
                        certified,
                        (r, ch, regs),
                    )
                },
            )
            .collect();
        let vertex_error = placed
            .iter()
            .map(|p| p.1)
            .filter(|e| e.is_finite())
            .fold(0.0, f64::max);
        let index = |k: u128| keys.binary_search(&k).expect("a vertex") as u32;
        // In leaf order: rayon's collect keeps it.
        let triangles: Vec<[u32; 3]> = per_leaf
            .par_iter()
            .flat_map_iter(|(t, _)| t.iter().map(|tri| tri.map(index)))
            .collect();
        Ok(FieldMesh {
            positions: placed.into_iter().map(|p| p.0).collect(),
            triangles,
            hidden,
            uncertain,
            vertex_error,
        })
    }

    /// The vertex on the edge from `lower` to `upper` (leaf units), whose
    /// ends differ in sign, `lower` inside when `inside_lower`; and its
    /// error bound (infinite when the ends' signs aren't certified).
    #[allow(clippy::too_many_arguments)]
    fn vertex(
        &self,
        tape: &crate::tape::Tape,
        lower: [u32; 3],
        upper: [u32; 3],
        inside_lower: bool,
        certified: bool,
        (r, ch, regs): (
            &mut Vec<Interval>,
            &mut Vec<crate::tape::Choice>,
            &mut Vec<f64>,
        ),
    ) -> ([f64; 3], f64) {
        let a = [0, 1, 2].map(|i| self.at(i, lower[i]));
        let b = [0, 1, 2].map(|i| self.at(i, upper[i]));
        let along = |t: f64| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
        // Bisect by point values, which are cheap, then certify the
        // bracket's ends by intervals; where rounding misled the point
        // values, bisect again by intervals alone.
        // Point registers are reused from vertex to vertex (#1849).
        let inside_at = |t: f64, regs: &mut Vec<f64>| eval::point(tape, along(t), regs) < 0.0;
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for _ in 0..BISECTIONS {
            let mid = lo + (hi - lo) / 2.0;
            if inside_at(mid, regs) == inside_lower {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let holds =
            |t: f64, want: bool, r: &mut Vec<Interval>, ch: &mut Vec<crate::tape::Choice>| {
                t == 0.0 || t == 1.0 || eval::sign(tape, along(t), r, ch) == Some(want)
            };
        if !(holds(lo, inside_lower, r, ch) && holds(hi, !inside_lower, r, ch)) {
            (lo, hi) = (0.0, 1.0);
            for _ in 0..BISECTIONS {
                let mid = lo + (hi - lo) / 2.0;
                match eval::sign(tape, along(mid), r, ch) {
                    Some(inside) if inside == inside_lower => lo = mid,
                    Some(_) => hi = mid,
                    // Within rounding of zero: the vertex goes here, and
                    // the bracket, whose ends are certified, holds a root.
                    None => break,
                }
            }
        }
        let t = (lo + (hi - lo) / 2.0).clamp(END_GAP, 1.0 - END_GAP);
        let len = {
            let d = [0, 1, 2].map(|i| b[i] - a[i]);
            ryukei::math::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
        };
        let err = if certified {
            (hi - lo) * len + END_GAP * len
        } else {
            f64::INFINITY
        };
        (along(t), err)
    }

    /// The mesh's outward normals, one per position, from the field's
    /// gradient by central differences a sixteenth of a resolution wide,
    /// each on the shortest kept tape holding its stencil.
    pub fn normals(&self, m: &FieldMesh, c: &Classified) -> Vec<[f64; 3]> {
        let h = self.resolution() / 16.0;
        m.positions
            .par_iter()
            .map_init(Vec::new, |r, &p| {
                let tape = self.tape_for(c, p.map(|x| x - h), p.map(|x| x + h));
                let g = eval::gradient(tape, p, h, r);
                let n = ryukei::math::sqrt(g[0] * g[0] + g[1] * g[1] + g[2] * g[2]);
                if n > 0.0 {
                    g.map(|x| x / n)
                } else {
                    [0.0, 0.0, 1.0]
                }
            })
            .collect()
    }
}

/// What [`FieldMesh::check`] found wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshProblem {
    /// A triangle naming one position twice.
    Degenerate { triangle: usize },
    /// An edge not used exactly once each way.
    Edge {
        from: u32,
        to: u32,
        forward: u32,
        backward: u32,
    },
    /// A vertex whose triangles don't make one fan.
    Vertex { position: u32 },
}

impl FieldMesh {
    /// Closed, oriented and manifold: every edge used once each way, and
    /// each vertex's triangles one fan about it.
    pub fn check(&self) -> Result<(), MeshProblem> {
        let mut uses: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
        for (k, t) in self.triangles.iter().enumerate() {
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                return Err(MeshProblem::Degenerate { triangle: k });
            }
            for e in 0..3 {
                let (a, b) = (t[e], t[(e + 1) % 3]);
                let u = uses.entry((a.min(b), a.max(b))).or_default();
                if a < b { u.0 += 1 } else { u.1 += 1 }
            }
        }
        for (&(from, to), &(forward, backward)) in &uses {
            if forward != 1 || backward != 1 {
                return Err(MeshProblem::Edge {
                    from,
                    to,
                    forward,
                    backward,
                });
            }
        }
        // Each vertex's fan: the next corner after it in each triangle
        // maps to the one after that; one cycle through all of them.
        let mut next: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
        for t in &self.triangles {
            for e in 0..3 {
                next.entry(t[e])
                    .or_default()
                    .push((t[(e + 1) % 3], t[(e + 2) % 3]));
            }
        }
        for (&v, ring) in &next {
            let map: BTreeMap<u32, u32> = ring.iter().copied().collect();
            if map.len() != ring.len() {
                return Err(MeshProblem::Vertex { position: v });
            }
            let start = ring[0].0;
            let (mut at, mut n) = (start, 0);
            loop {
                at = map[&at];
                n += 1;
                if at == start {
                    break;
                }
                if n > ring.len() {
                    return Err(MeshProblem::Vertex { position: v });
                }
            }
            if n != ring.len() {
                return Err(MeshProblem::Vertex { position: v });
            }
        }
        Ok(())
    }

    /// The volume the triangles enclose, by the divergence theorem.
    pub fn volume(&self) -> f64 {
        self.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.positions[i as usize]);
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum()
    }

    /// As ryukei's mesh, which ryuformats' writers, ryucad's display
    /// meshes and renders take: one corner per position, no faces or
    /// edges.
    pub fn to_body_mesh(&self, normals: &[[f64; 3]]) -> BodyMesh {
        BodyMesh {
            positions: self
                .positions
                .iter()
                .map(|p| Point3::new(p[0], p[1], p[2]))
                .collect(),
            corners: normals
                .iter()
                .enumerate()
                .map(|(k, n)| Corner {
                    position: k as u32,
                    uv: Point2::new(0.0, 0.0),
                    normal: Vector3::new(n[0], n[1], n[2])
                        .normalize()
                        .unwrap_or(UnitVector3::Z),
                })
                .collect(),
            triangles: self.triangles.clone(),
            faces: Vec::new(),
            edges: Vec::new(),
            faults: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{Node, Tpms};
    use ryukei::geom::Rigid;

    fn meshed(node: &Node, res: f64) -> (Field, Classified, FieldMesh) {
        let f = Field::new(node, res).unwrap();
        let c = f.classify(&Work::unlimited()).unwrap();
        let m = f.mesh(&c, &Work::unlimited()).unwrap();
        (f, c, m)
    }

    /// Every Kuhn tetrahedron's case gives triangles facing out: their
    /// normals point from the inside corners to the outside ones.
    #[test]
    fn every_case_faces_out() {
        for t in oriented_kuhn() {
            let p = t.map(|c| offset(c).map(f64::from));
            for mask in 1..15u8 {
                let inside: [bool; 4] = core::array::from_fn(|i| mask >> i & 1 == 1);
                let mut tris = Vec::new();
                tet_triangles(inside, &mut tris);
                let mid = |(i, j): (usize, usize)| [0, 1, 2].map(|a| (p[i][a] + p[j][a]) / 2.0);
                let centre = |want: bool| {
                    let s: Vec<_> = (0..4).filter(|&i| inside[i] == want).collect();
                    [0, 1, 2].map(|a| s.iter().map(|&i| p[i][a]).sum::<f64>() / s.len() as f64)
                };
                let (ci, co) = (centre(true), centre(false));
                let dir = [0, 1, 2].map(|a| co[a] - ci[a]);
                for tri in tris {
                    let [a, b, c] = tri.map(mid);
                    let u = [0, 1, 2].map(|k| b[k] - a[k]);
                    let v = [0, 1, 2].map(|k| c[k] - a[k]);
                    let n = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    let dot = n[0] * dir[0] + n[1] * dir[1] + n[2] * dir[2];
                    assert!(dot > 0.0, "{t:?} {inside:?}");
                }
            }
        }
    }

    /// A ball meshes closed, and its mesh's volume lies within the
    /// classification's certified bound.
    #[test]
    fn leaf_tapes_mesh_the_same_bits_and_are_shorter() {
        let node = crate::testing::infill_bracket_miniature();
        let f = Field::new(&node, 2.5e-4).unwrap();
        let c = f.classify(&Work::unlimited()).unwrap();
        assert_eq!(c.tapes.len(), c.leaves.len());
        let full = f.tape().len();
        let short = c.tapes.iter().map(|t| t.len()).sum::<usize>() / c.tapes.len();
        assert!(short * 2 < full, "leaves' tapes average {short} of {full}");
        let m = f.mesh(&c, &Work::unlimited()).unwrap();
        // The whole tape at every corner and vertex, as 1.B meshed.
        let whole = Classified {
            tapes: vec![std::sync::Arc::clone(f.tape()); c.leaves.len()],
            upper: Vec::new(),
            ..c.clone()
        };
        assert_eq!(m, f.mesh(&whole, &Work::unlimited()).unwrap());
        assert_eq!(f.normals(&m, &c), f.normals(&m, &whole));
    }

    #[test]
    fn a_ball_meshes_closed_within_its_volume_bound() {
        let ball = Node::Ball {
            place: Rigid::IDENTITY,
            radius: 0.01,
        };
        let (f, c, m) = meshed(&ball, 5e-4);
        m.check().unwrap();
        assert!(m.hidden.is_empty());
        assert!(m.uncertain < 200, "{} corners on the sphere", m.uncertain);
        let v = f.volume(&c);
        assert!(
            (m.volume() - v.value).abs() <= v.bound,
            "{} against {v:?}",
            m.volume()
        );
        assert!(m.vertex_error < 5e-4 * 3f64.sqrt() / 1000.0);
        let truth = 4.0 / 3.0 * core::f64::consts::PI * 1e-6;
        assert!((m.volume() - truth).abs() / truth < 0.01);
        let n = f.normals(&m, &c);
        for (p, n) in m.positions.iter().zip(&n) {
            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            let dot = (p[0] * n[0] + p[1] * n[1] + p[2] * n[2]) / r;
            assert!(dot > 0.99, "{p:?} {n:?}");
        }
        let body = m.to_body_mesh(&n);
        assert_eq!(body.welded_triangles().count(), m.triangles.len());
    }

    /// A ball smaller than a cell, between corners: no corner sees it,
    /// nothing beside it is meshed, and splitting can't prove it away,
    /// so it is counted hidden.
    #[test]
    fn a_feature_between_corners_is_counted_hidden() {
        let res = 1e-3;
        let tiny = Node::Ball {
            place: Rigid::IDENTITY,
            radius: 0.3 * res,
        };
        let (_, c, m) = meshed(&tiny, res);
        assert!(m.triangles.is_empty());
        // The ball touches the faces of the cells round it, so a few
        // leaves may each hold some of it; at least one is counted.
        assert!(
            !m.hidden.is_empty() && m.hidden.len() <= c.leaves.len(),
            "{} of {}",
            m.hidden.len(),
            c.leaves.len()
        );
    }

    /// Keys hold every corner of the deepest octree, `2^MAX_DEPTH` on
    /// every axis included, and sort x first.
    #[test]
    fn keys_hold_the_deepest_corners() {
        let far = 1u32 << crate::octree::MAX_DEPTH;
        for p in [
            [0, 0, 0],
            [far, 0, 0],
            [0, far, 0],
            [0, 0, far],
            [far, far, far],
        ] {
            assert_eq!(corner_unpack(corner_key(p)), p);
            for step in 1..8u8 {
                assert_eq!(edge_unpack(edge_key(p, step)), (p, step));
            }
        }
        assert!(edge_key([far, 0, 0], 1) > edge_key([far - 1, far, far], 7));
        assert!(corner_key([far, 0, 0]) > corner_key([far - 1, far, far]));
    }

    /// A small feature far from the origin at the deepest octree: two
    /// 10 µm balls 0.6 m apart at 1 µm, which needs all twenty levels.
    /// The mesh is closed and every vertex lies on one ball's surface
    /// within a leaf's diagonal (review of PR #1765).
    #[test]
    fn a_small_feature_far_away_meshes_at_the_deepest_level() {
        let r = 1e-5;
        let ball = |x: f64| Node::Ball {
            place: Rigid::translation(ryukei::geom::Vector3::new(x, 0.0, 0.0)),
            radius: r,
        };
        let res = crate::octree::MIN_RESOLUTION;
        let (f, _, m) = meshed(&Node::Union(vec![ball(0.0), ball(0.6)]), res);
        assert_eq!(f.depth(), crate::octree::MAX_DEPTH);
        m.check().unwrap();
        let near = |c: f64| {
            m.positions
                .iter()
                .filter(|p| (p[0] - c).abs() < 1e-3)
                .count()
        };
        assert!(
            near(0.0) > 100 && near(0.6) > 100,
            "{} {}",
            near(0.0),
            near(0.6)
        );
        for p in &m.positions {
            let c = if p[0] > 0.3 { 0.6 } else { 0.0 };
            let dx = p[0] - c;
            let d = (dx * dx + p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!(
                (d - r).abs() <= 1.8 * res,
                "{p:?} is {d} from a centre, radius {r}"
            );
        }
    }

    /// A gyroid sheet clipped by a box: closed and manifold, one thread
    /// and four the same bits.
    #[test]
    fn a_gyroid_meshes_closed_and_alike_on_any_thread_count() {
        let node = Node::Intersect(vec![
            Node::Sheet {
                of: Box::new(Node::Tpms {
                    kind: Tpms::Gyroid,
                    cell: [0.008; 3],
                    phase: [0.0; 3],
                }),
                thickness: 6e-4,
            },
            Node::Box {
                place: Rigid::IDENTITY,
                size: [0.012; 3],
            },
        ]);
        let run = |n: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| meshed(&node, 2e-4).2)
        };
        let one = run(1);
        one.check().unwrap();
        assert!(one.triangles.len() > 10_000);
        assert_eq!(one, run(4));
    }
}
