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
        // The mesher's vertices each vertex now stands for, each with its
        // witness in the block that holds it.
        let mut absorbed: Vec<Vec<Absorbed>> = pos.iter().map(|&p| vec![(p, NO_WITNESS)]).collect();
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
        absorbed: &mut [Vec<Absorbed>],
        field: &Field,
        c: &Classified,
        chord: f64,
    ) -> Vec<Done> {
        let Pass { blocks, count } = self;
        let lists: Vec<Vec<Vec<Absorbed>>> = blocks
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
            .map_init(Scratch::default, |scratch, ((verts, inside), lists)| {
                let mut b = Block::new(pos, tris, &count, verts, inside, lists, field, c, chord);
                b.run(scratch);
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
    lists: Vec<Vec<Absorbed>>,
    removed: Vec<u32>,
    tris: Vec<(u32, Option<[u32; 3]>)>,
}

/// The blocks' results written back, and the mesh compacted in order.
fn apply(
    pos: &mut Vec<P>,
    tris: &mut Vec<[u32; 3]>,
    absorbed: &mut Vec<Vec<Absorbed>>,
    done: Vec<Done>,
) {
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

/// No witness: the point is checked against its whole fan.
const NO_WITNESS: u64 = u64::MAX;

/// A mesher's vertex a vertex stands for, and its witness.
type Absorbed = (P, u64);

/// A witness: a triangle and its version, packed.
fn witness(t: u32, version: u32) -> u64 {
    (u64::from(t) << 32) | u64::from(version)
}

/// One block's collapses. Every absorbed point keeps a witness, a
/// triangle of its vertex's fan (and that triangle's version) it was
/// found within the chord of; a triangle's version moves whenever its
/// corners do. While a witness's triangle is alive, at its version and
/// untouched by a collapse, the point is still within the chord of the
/// fan it is checked against, so the chord rule needn't scan the fan for
/// it: a shortcut, never a different answer (issue #1849).
struct Block<'a> {
    pos: &'a [P],
    gid: Vec<u32>,
    inside: Vec<u32>,
    tris: Vec<[u32; 3]>,
    alive: Vec<bool>,
    version: Vec<u32>,
    around: Vec<Vec<u32>>,
    full: Vec<bool>,
    removed: Vec<bool>,
    /// Each vertex's absorbed points, with their witnesses:
    /// [`NO_WITNESS`] until one is found in this block.
    absorbed: Vec<Vec<Absorbed>>,
    field: &'a Field,
    c: &'a Classified,
    chord: f64,
    h: f64,
}

/// What [`Block::may`] reuses from one call to the next, so the hot loop
/// allocates nothing.
#[derive(Default)]
struct Scratch {
    regs: Vec<f64>,
    rv: Vec<u32>,
    moved: Vec<[P; 3]>,
    fan: Vec<(u32, [P; 3])>,
    /// Witnesses found by a scan: the vertex whose list holds the point,
    /// its index there, and the triangle.
    found: Vec<(u32, u32, u32)>,
}

impl<'a> Block<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        pos: &'a [P],
        tris: &[[u32; 3]],
        count: &[u32],
        gid: Vec<u32>,
        inside: Vec<u32>,
        mut absorbed: Vec<Vec<Absorbed>>,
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
        // Sized to the vertex's triangles, so building it never grows it.
        let mut around: Vec<Vec<u32>> = gid
            .iter()
            .map(|&g| Vec::with_capacity(count[g as usize] as usize))
            .collect();
        for (k, t) in ltris.iter().enumerate() {
            for &v in t {
                around[v as usize].push(k as u32);
            }
        }
        let full = (0..gid.len())
            .map(|i| around[i].len() as u32 == count[gid[i] as usize])
            .collect();
        // The last block's witnesses name its triangles, not these.
        for l in &mut absorbed {
            for x in l {
                x.1 = NO_WITNESS;
            }
        }
        Block {
            pos,
            alive: vec![true; ltris.len()],
            version: vec![0; ltris.len()],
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

    /// The vertices beside `v`, sorted, into `r`.
    fn ring(&self, v: usize, r: &mut Vec<u32>) {
        r.clear();
        r.extend(
            self.around[v]
                .iter()
                .flat_map(|&t| self.tris[t as usize])
                .filter(|&w| w as usize != v),
        );
        r.sort_unstable();
        r.dedup();
    }

    /// Triangle `t` after collapsing `u → v`, `None` when it goes.
    fn after(&self, t: u32, u: usize, v: usize) -> Option<[u32; 3]> {
        let tri = self.tris[t as usize];
        if tri.contains(&(u as u32)) && tri.contains(&(v as u32)) {
            None
        } else {
            Some(tri.map(|w| if w as usize == u { v as u32 } else { w }))
        }
    }

    /// Whether witness `x` still holds for a collapse moving `u`.
    fn holds(&self, x: u64, u: usize) -> bool {
        if x == NO_WITNESS {
            return false;
        }
        let t = (x >> 32) as usize;
        self.alive[t] && self.version[t] == x as u32 && !self.tris[t].contains(&(u as u32))
    }

    /// 1.B's rules for `u → v`: link condition, turn, chord over every
    /// changed fan, then the centroid estimate on the shortest tape. Each
    /// rule is a pure test, so their order doesn't change the answer: the
    /// turn goes first, as it refuses most and needs no ring. The
    /// witnesses its scans found are left in `s.found`.
    fn may(&self, u: usize, v: usize, ru: &[u32], s: &mut Scratch) -> bool {
        s.found.clear();
        s.moved.clear();
        for &t in &self.around[u] {
            let Some(new) = self.after(t, u, v) else {
                continue;
            };
            let [a, b, c] = self.tris[t as usize].map(|w| self.p(w));
            let [na, nb, nc] = new.map(|w| self.p(w));
            let n0 = cross(sub(b, a), sub(c, a));
            let n1 = cross(sub(nb, na), sub(nc, na));
            let (l0, l1) = (dot(n0, n0), dot(n1, n1));
            if l1 <= 0.0 || dot(n0, n1) <= MAX_TURN_COS * ryukei::math::sqrt(l0 * l1) {
                return false;
            }
            s.moved.push([na, nb, nc]);
        }
        self.ring(v, &mut s.rv);
        let shared = ru.iter().filter(|w| s.rv.binary_search(w).is_ok()).count();
        if shared != 2 || ru.len() + s.rv.len() < 7 {
            return false;
        }
        for &w in ru {
            let wi = w as usize;
            s.fan.clear();
            let fan_of = |x: usize| {
                self.around[x]
                    .iter()
                    .filter_map(|&t| self.after(t, u, v).map(|n| (t, n.map(|y| self.p(y)))))
            };
            s.fan.extend(fan_of(wi));
            if wi == v {
                s.fan.extend(fan_of(u));
            }
            let lists: &[(u32, &[Absorbed])] = &[
                (w, &self.absorbed[wi]),
                (u as u32, if wi == v { &self.absorbed[u] } else { &[] }),
            ];
            for &(owner, points) in lists {
                for (i, &(q, x)) in points.iter().enumerate() {
                    // A witness is the owner's own fan's: never for u's
                    // points, checked against v's.
                    if owner == w && self.holds(x, u) {
                        continue;
                    }
                    let Some(&(t, _)) = s
                        .fan
                        .iter()
                        .find(|&&(_, [a, b, c])| point_triangle(q, a, b, c) <= self.chord)
                    else {
                        return false;
                    };
                    s.found.push((owner, i as u32, t));
                }
            }
        }
        for [a, b, c] in s.moved.iter().copied() {
            let centroid = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            let tape = self
                .field
                .tape_for(self.c, centroid, centroid.map(|x| x + self.h));
            let f = eval::point(tape, centroid, &mut s.regs);
            let g = [0, 1, 2].map(|k| {
                let mut q = centroid;
                q[k] += self.h;
                (eval::point(tape, q, &mut s.regs) - f) / self.h
            });
            let gl = ryukei::math::sqrt(dot(g, g));
            if !(gl > 0.0 && f.abs() / gl <= self.chord) {
                return false;
            }
        }
        true
    }

    /// Keeps the witnesses `may` found that hold whatever it answered:
    /// the owner's own, on a triangle the collapse doesn't touch.
    fn keep_untouched(&mut self, found: &[(u32, u32, u32)], u: usize) {
        for &(owner, i, t) in found {
            if owner as usize != u && !self.tris[t as usize].contains(&(u as u32)) {
                self.absorbed[owner as usize][i as usize].1 = witness(t, self.version[t as usize]);
            }
        }
    }

    /// Collapses from a queue in vertex order, each collapse queueing the
    /// rings it changed, until none is left.
    fn run(&mut self, s: &mut Scratch) {
        let n = self.gid.len();
        let mut queued = vec![true; n];
        let mut q: std::collections::VecDeque<u32> = (0..n as u32).collect();
        let (mut ru, mut rv, mut rw) = (Vec::new(), Vec::new(), Vec::new());
        // Every rule `may` applies to `u → v` reads only the fans of `u`
        // and its ring (`v` among them) and fixed positions, so a vertex
        // none of whose collapses passed, all of those fans unchanged
        // since, would fail again: it is skipped (issue #1849). A fan
        // changes only when a collapse rewrites one of its triangles, so
        // each collapse stamps the vertices of its own fan.
        let mut epoch = 0u64;
        let mut stamp = vec![0u64; n];
        let mut failed = vec![u64::MAX; n];
        while let Some(u) = q.pop_front() {
            let u = u as usize;
            queued[u] = false;
            if self.removed[u] || !self.full[u] {
                continue;
            }
            self.ring(u, &mut ru);
            if !ru.iter().all(|&w| self.full[w as usize]) {
                continue;
            }
            let f = failed[u];
            if f != u64::MAX && stamp[u] <= f && ru.iter().all(|&w| stamp[w as usize] <= f) {
                continue;
            }
            let mut to = None;
            for &v in &ru {
                let ok = self.may(u, v as usize, &ru, s);
                let found = std::mem::take(&mut s.found);
                self.keep_untouched(&found, u);
                s.found = found;
                if ok {
                    to = Some(v as usize);
                    break;
                }
            }
            let Some(v) = to else {
                failed[u] = epoch;
                continue;
            };
            epoch += 1;
            for &w in ru.iter().chain([&(u as u32)]) {
                stamp[w as usize] = epoch;
            }
            for t in std::mem::take(&mut self.around[u]) {
                let tri = self.tris[t as usize];
                self.version[t as usize] += 1;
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
            // The accepted collapse's scans found every point a triangle
            // of its fan now, moved ones too.
            for &(owner, i, t) in &s.found {
                self.absorbed[owner as usize][i as usize].1 = witness(t, self.version[t as usize]);
            }
            let mine = std::mem::take(&mut self.absorbed[u]);
            self.absorbed[v].extend(mine);
            self.removed[u] = true;
            self.ring(v, &mut rv);
            rv.push(v as u32);
            for &w in &rv {
                self.ring(w as usize, &mut rw);
                for x in std::iter::once(w).chain(rw.iter().copied()) {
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
