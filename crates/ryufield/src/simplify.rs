//! Chord simplification (design 1480, "Meshing"): edges collapse onto
//! one of their ends, so every vertex left is one the mesher placed (on
//! the surface to its bracket), and a collapse is kept only when
//!
//! - the mesh stays closed and manifold (the link condition),
//! - no triangle turns by more than [`MAX_TURN_COS`]'s angle,
//! - every vertex the mesher placed stays within the chord of the fan of
//!   the vertex that stands for it (its own until it is removed, then
//!   the one it was collapsed into), checked for every fan a collapse
//!   changes (one-sided, surface samples to mesh, exact in f64), and
//! - each new triangle's centroid is within the chord of the surface by
//!   the field's first-order distance `|f| / |∇f|` (an estimate).
//!
//! The mesh's vertices are split into cubes of [`BLOCK`] leaves (Morton
//! blocks with fixed seams, ryufield 1.C). Each cube collapses its own
//! vertices one after another, in vertex order, from a queue; a vertex is
//! eligible only when its triangles and its ring's are all in the cube.
//! The cubes run in parallel and no two touch a vertex the other may, so
//! the result is the same bits on any thread count. The seams left between
//! cubes are taken by the next passes, the cubes shifted by half a cube
//! along each set of axes in turn ([`SHIFTS`]); cycles of the eight repeat
//! while one removes more than a thousandth of the vertices, at most
//! [`MAX_CYCLES`].

use crate::error::FieldError;
use crate::eval;
use crate::mesh::FieldMesh;
use crate::octree::{Classified, Field};
use rayon::prelude::*;
use ryukei::work::Work;

/// A collapse may turn a triangle's normal by at most 60 degrees.
pub const MAX_TURN_COS: f64 = 0.5;

type P = [f64; 3];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The distance from `p` to the triangle `abc` (Ericson's closest point,
/// "Real-Time Collision Detection", 5.1.5).
pub fn point_triangle(p: P, a: P, b: P, c: P) -> f64 {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let at = |q: P| ryukei::math::sqrt(dot(sub(p, q), sub(p, q)));
    let lerp = |x: P, y: P, t: f64| {
        [
            x[0] + (y[0] - x[0]) * t,
            x[1] + (y[1] - x[1]) * t,
            x[2] + (y[2] - x[2]) * t,
        ]
    };
    if d1 <= 0.0 && d2 <= 0.0 {
        return at(a);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return at(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return at(lerp(a, b, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return at(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return at(lerp(a, c, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return at(lerp(b, c, (d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    at([
        a[0] + ab[0] * v + ac[0] * w,
        a[1] + ab[1] * v + ac[1] * w,
        a[2] + ab[2] * v + ac[2] * w,
    ])
}

/// A block's side, in leaves.
pub const BLOCK: u32 = 32;

/// The blocks' shifts by half a block, in the order passes take them: as
/// bits, x 1, y 2, z 4.
const SHIFTS: [u32; 8] = [0, 7, 1, 6, 2, 5, 3, 4];

/// Cycles of the eight shifts at most. One: on the gate's bracket the
/// first cycle takes 3.15 M vertices to 238 k and a second removed 43 more
/// for 2.5 s of its 16 (four threads, davids-m4), so later cycles are
/// kept for a cap raised later, not run.
const MAX_CYCLES: usize = 1;

impl FieldMesh {
    /// The mesh with edges collapsed while the chord holds (see the
    /// module's rules). `field` and `c` are what it was meshed from.
    pub fn simplify(
        &self,
        field: &Field,
        c: &Classified,
        chord: f64,
        work: &Work,
    ) -> Result<FieldMesh, FieldError> {
        let mut pos = self.positions.clone();
        let mut tris = self.triangles.clone();
        // The mesher's vertices each vertex now stands for.
        let mut absorbed: Vec<Vec<P>> = pos.iter().map(|&p| vec![p]).collect();
        let side = field.resolution() * f64::from(BLOCK);
        let o = field.origin();
        for _cycle in 0..MAX_CYCLES {
            let start = pos.len();
            for shift in SHIFTS {
                if work.cancelled() {
                    return Err(FieldError::Cancelled);
                }
                let half = [0, 1, 2].map(|a| if shift >> a & 1 == 1 { side / 2.0 } else { 0.0 });
                let block_of = |p: P| -> [i64; 3] {
                    [0, 1, 2].map(|a| ((p[a] - o[a] + half[a]) / side).floor() as i64)
                };
                let pass = Pass::new(&pos, &tris, block_of);
                let done = pass.run(&pos, &tris, &mut absorbed, field, c, chord);
                // Always applied: the blocks hold every absorbed list, moved
                // out, even when none removed anything.
                apply(&mut pos, &mut tris, &mut absorbed, done);
            }
            if (start - pos.len()) * 1000 <= start {
                break;
            }
        }
        Ok(FieldMesh {
            positions: pos,
            triangles: tris,
            hidden: self.hidden.clone(),
            uncertain: self.uncertain,
            vertex_error: self.vertex_error,
        })
    }
}

/// One pass's blocks: each block's vertices and the triangles whose three
/// vertices are in it, in index order, and each vertex's triangle count.
struct Pass {
    blocks: Vec<(Vec<u32>, Vec<u32>)>,
    count: Vec<u32>,
}

impl Pass {
    fn new(pos: &[P], tris: &[[u32; 3]], block_of: impl Fn(P) -> [i64; 3] + Sync) -> Pass {
        let keys: Vec<[i64; 3]> = pos.par_iter().map(|&p| block_of(p)).collect();
        let mut order: Vec<u32> = (0..pos.len() as u32).collect();
        order.par_sort_by_key(|&v| (keys[v as usize], v));
        let mut index = vec![0u32; pos.len()];
        let mut blocks: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
        for (i, &v) in order.iter().enumerate() {
            if i == 0 || keys[v as usize] != keys[order[i - 1] as usize] {
                blocks.push((Vec::new(), Vec::new()));
            }
            index[v as usize] = blocks.len() as u32 - 1;
            blocks.last_mut().expect("one").0.push(v);
        }
        let mut count = vec![0u32; pos.len()];
        for (k, t) in tris.iter().enumerate() {
            for &v in t {
                count[v as usize] += 1;
            }
            let b = index[t[0] as usize];
            if index[t[1] as usize] == b && index[t[2] as usize] == b {
                blocks[b as usize].1.push(k as u32);
            }
        }
        Pass { blocks, count }
    }

    /// Every block collapsed, in parallel; each block's absorbed lists are
    /// moved into it and back, never copied.
    fn run(
        self,
        pos: &[P],
        tris: &[[u32; 3]],
        absorbed: &mut [Vec<P>],
        field: &Field,
        c: &Classified,
        chord: f64,
    ) -> Vec<Done> {
        let Pass { blocks, count } = self;
        let lists: Vec<Vec<Vec<P>>> = blocks
            .iter()
            .map(|(verts, _)| {
                verts
                    .iter()
                    .map(|&v| std::mem::take(&mut absorbed[v as usize]))
                    .collect()
            })
            .collect();
        let done: Vec<Done> = blocks
            .into_par_iter()
            .zip(lists)
            .map_init(Vec::new, |regs, ((verts, inside), lists)| {
                let mut b = Block::new(pos, tris, &count, verts, inside, lists, field, c, chord);
                b.run(regs);
                b.done(tris)
            })
            .collect();
        done
    }
}

/// What one block did: its vertices with their absorbed lists (empty
/// for those removed), the vertices it removed, and the triangles it
/// rewrote (`None` when gone).
struct Done {
    verts: Vec<u32>,
    lists: Vec<Vec<P>>,
    removed: Vec<u32>,
    tris: Vec<(u32, Option<[u32; 3]>)>,
}

/// The blocks' results written back, and the mesh compacted in order.
fn apply(pos: &mut Vec<P>, tris: &mut Vec<[u32; 3]>, absorbed: &mut Vec<Vec<P>>, done: Vec<Done>) {
    let n = pos.len();
    let mut removed = vec![false; n];
    let mut gone = vec![false; tris.len()];
    for d in done {
        for (v, l) in d.verts.into_iter().zip(d.lists) {
            absorbed[v as usize] = l;
        }
        for v in d.removed {
            removed[v as usize] = true;
        }
        for (k, t) in d.tris {
            match t {
                Some(t) => tris[k as usize] = t,
                None => gone[k as usize] = true,
            }
        }
    }
    let mut new_index = vec![u32::MAX; n];
    let mut kept = 0u32;
    for v in 0..n {
        if !removed[v] {
            new_index[v] = kept;
            pos.swap(kept as usize, v);
            absorbed.swap(kept as usize, v);
            kept += 1;
        }
    }
    pos.truncate(kept as usize);
    absorbed.truncate(kept as usize);
    let mut k = 0;
    tris.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
    for t in tris.iter_mut() {
        *t = t.map(|w| new_index[w as usize]);
    }
}

struct Block<'a> {
    pos: &'a [P],
    gid: Vec<u32>,
    inside: Vec<u32>,
    tris: Vec<[u32; 3]>,
    alive: Vec<bool>,
    around: Vec<Vec<u32>>,
    full: Vec<bool>,
    removed: Vec<bool>,
    absorbed: Vec<Vec<P>>,
    field: &'a Field,
    c: &'a Classified,
    chord: f64,
    h: f64,
}

impl<'a> Block<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        pos: &'a [P],
        tris: &[[u32; 3]],
        count: &[u32],
        gid: Vec<u32>,
        inside: Vec<u32>,
        absorbed: Vec<Vec<P>>,
        field: &'a Field,
        c: &'a Classified,
        chord: f64,
    ) -> Block<'a> {
        // `gid` is sorted (Pass::new sorts by block, then vertex).
        let local = |v: u32| gid.binary_search(&v).expect("a block's vertex") as u32;
        let ltris: Vec<[u32; 3]> = inside
            .iter()
            .map(|&t| tris[t as usize].map(local))
            .collect();
        let mut around = vec![Vec::new(); gid.len()];
        for (k, t) in ltris.iter().enumerate() {
            for &v in t {
                around[v as usize].push(k as u32);
            }
        }
        let full = (0..gid.len())
            .map(|i| around[i].len() as u32 == count[gid[i] as usize])
            .collect();
        Block {
            pos,
            alive: vec![true; ltris.len()],
            removed: vec![false; gid.len()],
            tris: ltris,
            around,
            full,
            absorbed,
            gid,
            inside,
            field,
            c,
            chord,
            h: field.resolution() / 16.0,
        }
    }

    fn p(&self, w: u32) -> P {
        self.pos[self.gid[w as usize] as usize]
    }

    fn ring(&self, v: usize) -> Vec<u32> {
        let mut r: Vec<u32> = self.around[v]
            .iter()
            .flat_map(|&t| self.tris[t as usize])
            .filter(|&w| w as usize != v)
            .collect();
        r.sort_unstable();
        r.dedup();
        r
    }

    /// 1.B's rules for `u → v`: link condition, turn, chord over every
    /// changed fan, then the centroid estimate on the shortest tape.
    fn may(&self, u: usize, v: usize, ru: &[u32], regs: &mut Vec<f64>) -> bool {
        let rv = self.ring(v);
        let shared = ru.iter().filter(|w| rv.binary_search(w).is_ok()).count();
        if shared != 2 || ru.len() + rv.len() < 7 {
            return false;
        }
        let after = |t: u32| -> Option<[u32; 3]> {
            let tri = self.tris[t as usize];
            if tri.contains(&(u as u32)) && tri.contains(&(v as u32)) {
                None
            } else {
                Some(tri.map(|w| if w as usize == u { v as u32 } else { w }))
            }
        };
        let mut moved = Vec::new();
        for &t in &self.around[u] {
            let Some(new) = after(t) else { continue };
            let [a, b, c] = self.tris[t as usize].map(|w| self.p(w));
            let [na, nb, nc] = new.map(|w| self.p(w));
            let n0 = cross(sub(b, a), sub(c, a));
            let n1 = cross(sub(nb, na), sub(nc, na));
            let (l0, l1) = (dot(n0, n0), dot(n1, n1));
            if l1 <= 0.0 || dot(n0, n1) <= MAX_TURN_COS * ryukei::math::sqrt(l0 * l1) {
                return false;
            }
            moved.push([na, nb, nc]);
        }
        let mut fan: Vec<[P; 3]> = Vec::new();
        for &w in ru {
            let w = w as usize;
            fan.clear();
            fan.extend(
                self.around[w]
                    .iter()
                    .filter_map(|&t| after(t))
                    .map(|t| t.map(|x| self.p(x))),
            );
            if w == v {
                fan.extend(
                    self.around[u]
                        .iter()
                        .filter_map(|&t| after(t))
                        .map(|t| t.map(|x| self.p(x))),
                );
            }
            let extra: &[P] = if w == v { &self.absorbed[u] } else { &[] };
            for &q in self.absorbed[w].iter().chain(extra) {
                if !fan
                    .iter()
                    .any(|&[a, b, c]| point_triangle(q, a, b, c) <= self.chord)
                {
                    return false;
                }
            }
        }
        for [a, b, c] in moved {
            let centroid = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            let tape = self
                .field
                .tape_for(self.c, centroid, centroid.map(|x| x + self.h));
            let f = eval::point(tape, centroid, regs);
            let g = [0, 1, 2].map(|k| {
                let mut q = centroid;
                q[k] += self.h;
                (eval::point(tape, q, regs) - f) / self.h
            });
            let gl = ryukei::math::sqrt(dot(g, g));
            if !(gl > 0.0 && f.abs() / gl <= self.chord) {
                return false;
            }
        }
        true
    }

    /// Collapses from a queue in vertex order, each collapse queueing the
    /// rings it changed, until none is left.
    fn run(&mut self, regs: &mut Vec<f64>) {
        let n = self.gid.len();
        let mut queued = vec![true; n];
        let mut q: std::collections::VecDeque<u32> = (0..n as u32).collect();
        while let Some(u) = q.pop_front() {
            let u = u as usize;
            queued[u] = false;
            let ru = self.ring(u);
            if self.removed[u] || !self.full[u] || !ru.iter().all(|&w| self.full[w as usize]) {
                continue;
            }
            let Some(&v) = ru.iter().find(|&&v| self.may(u, v as usize, &ru, regs)) else {
                continue;
            };
            let v = v as usize;
            for t in std::mem::take(&mut self.around[u]) {
                let tri = self.tris[t as usize];
                if tri.contains(&(v as u32)) {
                    self.alive[t as usize] = false;
                    for &w in &tri {
                        if w as usize != u {
                            self.around[w as usize].retain(|&x| x != t);
                        }
                    }
                } else {
                    self.tris[t as usize] = tri.map(|w| if w as usize == u { v as u32 } else { w });
                    self.around[v].push(t);
                }
            }
            self.around[v].sort_unstable();
            let mine = std::mem::take(&mut self.absorbed[u]);
            self.absorbed[v].extend(mine);
            self.removed[u] = true;
            for w in self.ring(v).into_iter().chain([v as u32]) {
                for x in std::iter::once(w).chain(self.ring(w as usize)) {
                    if !queued[x as usize] && !self.removed[x as usize] {
                        queued[x as usize] = true;
                        q.push_back(x);
                    }
                }
            }
        }
    }

    fn done(self, tris: &[[u32; 3]]) -> Done {
        let removed: Vec<u32> = (0..self.gid.len())
            .filter(|&i| self.removed[i])
            .map(|i| self.gid[i])
            .collect();
        let mut out = Vec::new();
        if !removed.is_empty() {
            for (k, &g) in self.inside.iter().enumerate() {
                let t = self.alive[k].then(|| self.tris[k].map(|x| self.gid[x as usize]));
                if t != Some(tris[g as usize]) {
                    out.push((g, t));
                }
            }
        }
        Done {
            verts: self.gid,
            lists: self.absorbed,
            removed,
            tris: out,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{Node, Tpms};
    use ryukei::geom::Rigid;

    #[test]
    fn point_triangle_distances() {
        let (a, b, c) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(point_triangle([0.25, 0.25, 2.0], a, b, c), 2.0);
        assert_eq!(point_triangle([-3.0, 0.0, 4.0], a, b, c), 5.0);
        assert_eq!(point_triangle([0.5, -1.0, 0.0], a, b, c), 1.0);
        let d = point_triangle([1.0, 1.0, 0.0], a, b, c);
        assert!((d - 0.5f64.sqrt()).abs() < 1e-15);
    }

    fn simplified(node: &Node, res: f64, chord: f64) -> (FieldMesh, FieldMesh) {
        let f = Field::new(node, res).unwrap();
        let c = f.classify(&Work::unlimited()).unwrap();
        let m = f.mesh(&c, &Work::unlimited()).unwrap();
        let s = m.simplify(&f, &c, chord, &Work::unlimited()).unwrap();
        (m, s)
    }

    /// A ball's mesh shrinks, stays closed and manifold, keeps every
    /// original vertex within the chord, and its volume within the chord
    /// times its area.
    #[test]
    fn a_ball_simplifies_within_its_chord() {
        let r = 0.01;
        let ball = Node::Ball {
            place: Rigid::IDENTITY,
            radius: r,
        };
        let chord = 2e-5;
        let (m, s) = simplified(&ball, 5e-4, chord);
        // Above the `field` fuzz target's cap, which simplifies only
        // meshes under 3,000 triangles: simplify is tested at size here.
        assert!(m.triangles.len() > 3_000, "{}", m.triangles.len());
        s.check().unwrap();
        assert!(
            s.triangles.len() * 3 < m.triangles.len(),
            "{} from {}",
            s.triangles.len(),
            m.triangles.len()
        );
        for &p in m.positions.iter().step_by(7) {
            let d = s
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|w| s.positions[w as usize]);
                    point_triangle(p, a, b, c)
                })
                .fold(f64::INFINITY, f64::min);
            assert!(d <= chord, "{p:?} is {d} from the simplified mesh");
        }
        let area = 4.0 * core::f64::consts::PI * r * r;
        assert!((s.volume() - m.volume()).abs() <= chord * area);
    }

    #[test]
    fn a_gyroid_simplifies_closed_and_alike_on_any_thread_count() {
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
                size: [0.01; 3],
            },
        ]);
        let run = |n: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| simplified(&node, 2e-4, 2e-5))
        };
        let (m, s) = run(1);
        s.check().unwrap();
        assert!(
            s.triangles.len() * 2 < m.triangles.len(),
            "{} from {}",
            s.triangles.len(),
            m.triangles.len()
        );
        assert_eq!((m, s), run(4));
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "seconds in release, minutes in debug")]
    fn the_gates_miniature_simplifies_closed_within_its_chord_and_alike_on_any_thread_count() {
        let node = crate::testing::infill_bracket_miniature();
        let chord = 4e-6;
        let run = |n: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    let f = Field::new(&node, 4e-5).unwrap();
                    let c = f.classify(&Work::unlimited()).unwrap();
                    let m = f.mesh(&c, &Work::unlimited()).unwrap();
                    let s = m.simplify(&f, &c, chord, &Work::unlimited()).unwrap();
                    (m, s)
                })
        };
        let (m, s) = run(1);
        s.check().unwrap();
        assert!(
            s.triangles.len() * 4 < m.triangles.len(),
            "{} from {}",
            s.triangles.len(),
            m.triangles.len()
        );
        // Every mesher vertex within the chord of the simplified mesh
        // (by a nearest-point tree; `point_triangle` agrees with it, the
        // ball's test checks against it directly).
        let tree = ryukei::measure::MeshTree::new(
            s.triangles
                .iter()
                .map(|t| {
                    t.map(|w| {
                        let p = s.positions[w as usize];
                        ryukei::geom::Point3::new(p[0], p[1], p[2])
                    })
                })
                .collect(),
        );
        for &p in &m.positions {
            let d = tree
                .nearest_point(ryukei::geom::Point3::new(p[0], p[1], p[2]))
                .unwrap()
                .0;
            assert!(
                d <= chord * (1.0 + 1e-9),
                "{p:?} is {d} from the simplified mesh"
            );
        }
        assert_eq!(s, run(4).1);
    }
}
