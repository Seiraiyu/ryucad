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
//! Each round judges every vertex's collapse in parallel and keeps them
//! in vertex order, one per neighbourhood, and rounds repeat until none
//! is kept: the same bits on any thread count.

use crate::error::FieldError;
use crate::eval;
use crate::mesh::FieldMesh;
use crate::octree::Field;
use rayon::prelude::*;
use ryukei::work::Work;

/// A collapse may turn a triangle's normal by at most 60 degrees.
pub const MAX_TURN_COS: f64 = 0.5;

/// Rounds at most; each removes a share of what is left.
const MAX_ROUNDS: usize = 64;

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

impl FieldMesh {
    /// The mesh with edges collapsed while the chord holds (see the
    /// module's rules). `field` is the field it was made from.
    ///
    /// Each round, every vertex's first valid collapse (its ring in
    /// order) is found on the round's mesh, in parallel; then, in vertex
    /// order, a collapse `u → v` is kept when neither `u` nor any vertex
    /// of its ring is taken yet, and takes them. A collapse writes only
    /// triangles of `u`, `v`'s points and the rings of `u`'s ring, and
    /// reads only the fans of its own ring: two kept collapses' taken
    /// sets are apart, so neither reads what the other writes. Keeping
    /// them is the same as judging each after the others, and the result
    /// is the same bits on any thread count.
    pub fn simplify(
        &self,
        field: &Field,
        chord: f64,
        work: &Work,
    ) -> Result<FieldMesh, FieldError> {
        let mut pos = self.positions.clone();
        let mut tris = self.triangles.clone();
        // The mesher's vertices each vertex now stands for.
        let mut absorbed: Vec<Vec<P>> = pos.iter().map(|&p| vec![p]).collect();
        let h = field.resolution() / 16.0;
        // Each vertex's verdict from the round before, while nothing within
        // two rings of it has changed since: judging it again would give
        // the same answer, which is all it reads.
        let mut known: Vec<Option<Option<u32>>> = vec![None; pos.len()];
        for _ in 0..MAX_ROUNDS {
            if work.cancelled() {
                return Err(FieldError::Cancelled);
            }
            let n = pos.len();
            if n <= 4 {
                break;
            }
            let mut around: Vec<Vec<u32>> = vec![Vec::new(); n];
            for (k, t) in tris.iter().enumerate() {
                for &v in t {
                    around[v as usize].push(k as u32);
                }
            }
            let rings: Vec<Vec<u32>> = (0..n)
                .into_par_iter()
                .map(|v| {
                    let mut r: Vec<u32> = around[v]
                        .iter()
                        .flat_map(|&t| tris[t as usize])
                        .filter(|&w| w as usize != v)
                        .collect();
                    r.sort_unstable();
                    r.dedup();
                    r
                })
                .collect();
            let round = Round {
                pos: &pos,
                tris: &tris,
                around: &around,
                rings: &rings,
                absorbed: &absorbed,
                field,
                chord,
                h,
            };
            let proposed: Vec<Option<u32>> = (0..n)
                .into_par_iter()
                .map_init(Vec::new, |regs, u| {
                    known[u].unwrap_or_else(|| round.first_collapse(u, regs))
                })
                .collect();
            let mut locked = vec![false; n];
            let mut gone = vec![false; tris.len()];
            let mut removed = vec![false; n];
            let mut kept = 0usize;
            for u in 0..n {
                let Some(v) = proposed[u] else { continue };
                let v = v as usize;
                if locked[u] || rings[u].iter().any(|&w| locked[w as usize]) || n - kept <= 4 {
                    continue;
                }
                for &t in &around[u] {
                    let tri = tris[t as usize];
                    if tri.contains(&(v as u32)) {
                        gone[t as usize] = true;
                    } else {
                        tris[t as usize] = tri.map(|w| if w as usize == u { v as u32 } else { w });
                    }
                }
                let mine = std::mem::take(&mut absorbed[u]);
                absorbed[v].extend(mine);
                removed[u] = true;
                locked[u] = true;
                for &w in &rings[u] {
                    locked[w as usize] = true;
                }
                kept += 1;
            }
            if kept == 0 {
                break;
            }
            // Whatever lies within two rings of a collapse's ends is judged
            // again next round; the rest keeps its verdict.
            let mut dirty = vec![false; n];
            for u in (0..n).filter(|&u| removed[u]) {
                let v = proposed[u].expect("a kept collapse") as usize;
                for &w in rings[u]
                    .iter()
                    .chain(&rings[v])
                    .chain([u as u32, v as u32].iter())
                {
                    dirty[w as usize] = true;
                    for &x in &rings[w as usize] {
                        dirty[x as usize] = true;
                    }
                }
            }
            // Compact: drop removed vertices and gone triangles, in order.
            let mut new_index = vec![u32::MAX; n];
            let mut next_pos = Vec::with_capacity(n - kept);
            let mut next_abs = Vec::with_capacity(n - kept);
            for v in 0..n {
                if !removed[v] {
                    new_index[v] = next_pos.len() as u32;
                    next_pos.push(pos[v]);
                    next_abs.push(std::mem::take(&mut absorbed[v]));
                }
            }
            tris = tris
                .iter()
                .zip(&gone)
                .filter(|(_, g)| !**g)
                .map(|(t, _)| t.map(|w| new_index[w as usize]))
                .collect();
            known = (0..n)
                .filter(|&v| !removed[v])
                .map(|v| {
                    if dirty[v] {
                        None
                    } else {
                        Some(proposed[v].map(|w| new_index[w as usize]))
                    }
                })
                .collect();
            pos = next_pos;
            absorbed = next_abs;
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

/// One round's mesh, read only while collapses are judged.
struct Round<'a> {
    pos: &'a [P],
    tris: &'a [[u32; 3]],
    around: &'a [Vec<u32>],
    rings: &'a [Vec<u32>],
    absorbed: &'a [Vec<P>],
    field: &'a Field,
    chord: f64,
    h: f64,
}

impl Round<'_> {
    /// `u`'s first neighbour it may collapse onto, in ring order.
    fn first_collapse(&self, u: usize, regs: &mut Vec<f64>) -> Option<u32> {
        let ru = &self.rings[u];
        ru.iter()
            .copied()
            .find(|&v| self.may_collapse(u, v as usize, regs))
    }

    fn may_collapse(&self, u: usize, v: usize, regs: &mut Vec<f64>) -> bool {
        let (ru, rv) = (&self.rings[u], &self.rings[v]);
        // The link condition: u and v share exactly the two vertices
        // opposite their edge, and v keeps three neighbours or more.
        let shared = ru.iter().filter(|w| rv.binary_search(w).is_ok()).count();
        if shared != 2 || ru.len() + rv.len() < 7 {
            return false;
        }
        let pos = |w: u32| self.pos[w as usize];
        let after = |t: u32| -> Option<[u32; 3]> {
            let tri = self.tris[t as usize];
            if tri.contains(&(u as u32)) && tri.contains(&(v as u32)) {
                None
            } else {
                Some(tri.map(|w| if w as usize == u { v as u32 } else { w }))
            }
        };
        // No moved triangle flips or turns too far.
        let mut moved = Vec::new();
        for &t in &self.around[u] {
            let tri = self.tris[t as usize];
            let Some(new) = after(t) else { continue };
            let [a, b, c] = tri.map(pos);
            let [na, nb, nc] = new.map(pos);
            let n0 = cross(sub(b, a), sub(c, a));
            let n1 = cross(sub(nb, na), sub(nc, na));
            let (l0, l1) = (dot(n0, n0), dot(n1, n1));
            if l1 <= 0.0 || dot(n0, n1) <= MAX_TURN_COS * ryukei::math::sqrt(l0 * l1) {
                return false;
            }
            moved.push([na, nb, nc]);
        }
        // Every fan the collapse changes (v's, and those of u's ring)
        // keeps the points its vertex stands for within the chord; u's
        // go to v.
        for &w in ru {
            let w = w as usize;
            let mut fan: Vec<[P; 3]> = self.around[w]
                .iter()
                .filter_map(|&t| after(t))
                .map(|t| t.map(pos))
                .collect();
            if w == v {
                fan.extend(
                    self.around[u]
                        .iter()
                        .filter_map(|&t| after(t))
                        .map(|t| t.map(pos)),
                );
            }
            let extra: &[P] = if w == v { &self.absorbed[u] } else { &[] };
            for &p in self.absorbed[w].iter().chain(extra) {
                if !fan
                    .iter()
                    .any(|&[a, b, c]| point_triangle(p, a, b, c) <= self.chord)
                {
                    return false;
                }
            }
        }
        // Each moved triangle's centroid near the surface, by estimate.
        for [a, b, c] in moved {
            let centroid = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            let f = eval::point(self.field.tape(), centroid, regs);
            let g = [0, 1, 2].map(|k| {
                let mut q = centroid;
                q[k] += self.h;
                (eval::point(self.field.tape(), q, regs) - f) / self.h
            });
            let gl = ryukei::math::sqrt(dot(g, g));
            if !(gl > 0.0 && f.abs() / gl <= self.chord) {
                return false;
            }
        }
        true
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
        let s = m.simplify(&f, chord, &Work::unlimited()).unwrap();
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
}
