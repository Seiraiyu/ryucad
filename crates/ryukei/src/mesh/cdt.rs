//! Constrained Delaunay triangulation in the plane, on exact predicates.
//!
//! Points are taken as exact (doc 12): `orient2d` locates them and orders
//! every triangle counterclockwise, and `incircle` decides every flip, so
//! no decision rests on a rounded sign. The triangulation starts as a
//! rectangle that every later point must lie in. Points are inserted by
//! Lawson's method: split the triangle (or edge) the point falls in, then
//! flip edges that fail the empty-circle test. A segment is forced in by
//! Sloan's method ("A fast algorithm for generating constrained Delaunay
//! triangulations", Computers & Structures 47, 1993): flip the edges it
//! crosses until it appears, then restore the empty-circle test around
//! it. Constrained ("fixed") edges are never flipped.
//!
//! Triangles are only ever split or flipped, never removed, so a triangle
//! index stays valid for the life of the triangulation. Every operation is
//! a fixed sequence of exact decisions: the same inputs in the same order
//! give the same triangles.

use crate::geom::Point2;
use crate::predicates::{Sign, incircle, orient2d};
use std::collections::{HashMap, VecDeque};

/// No neighbour: a side of the rectangle.
pub(crate) const NONE: u32 = u32::MAX;

/// A triangle: its corners counterclockwise, and for each corner `i` the
/// neighbour across the edge opposite it (from corner `i + 1` to corner
/// `i + 2`) and whether that edge is fixed.
#[derive(Clone, Debug, PartialEq)]
struct Tri {
    v: [u32; 3],
    n: [u32; 3],
    fixed: [bool; 3],
}

/// Where a point lies in the triangulation.
/// A point's exact key for finding duplicates, `-0.0` taken as `0.0`.
pub(crate) fn key(p: Point2) -> [u64; 2] {
    [(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits()]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Located {
    /// Strictly inside a triangle.
    Inside(u32),
    /// On the edge opposite corner `i` of a triangle.
    Edge(u32, usize),
    /// On a vertex.
    Vertex(u32),
}

/// Why a segment could not be forced in: it crosses a fixed edge, the one
/// given when the trace met it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Crossing(pub(crate) Option<[u32; 2]>);

/// Where tracing a segment stops short of its end.
enum Stop {
    /// At a vertex on the segment.
    Vertex(u32),
    /// At a fixed edge the segment crosses.
    Fixed([u32; 2]),
}

#[cfg(test)]
thread_local! {
    /// Triangles seen walking round vertices' fans, for tests of their cost.
    static FAN_STEPS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// Counts one triangle seen round a fan (tests only).
#[inline]
fn fan_step() {
    #[cfg(test)]
    FAN_STEPS.with(|s| s.set(s.get() + 1));
}

pub(crate) fn next(i: usize) -> usize {
    (i + 1) % 3
}

pub(crate) fn prev(i: usize) -> usize {
    (i + 2) % 3
}

#[derive(Clone, Debug)]
pub(crate) struct Cdt {
    points: Vec<Point2>,
    tris: Vec<Tri>,
    /// A triangle with each vertex as a corner.
    touch: Vec<u32>,
    /// Where point location starts: the last triangle made.
    hint: u32,
    /// Counts walk steps, so the walk varies which edge it tries first.
    turn: usize,
    /// For each triangle, the one it was split from (itself for the first
    /// two): area only moves between triangles across unfixed edges, so a
    /// new triangle is on the same side of every fixed edge as its origin.
    born: Vec<u32>,
    /// The origin of the triangles being made.
    origin: u32,
    /// Whether an exact tie in the empty-circle test is broken by vertex
    /// id ([`Cdt::incircle_by_id`]) everywhere it is asked, the restore
    /// after a segment included. Off, a tie never flips. Points inserted
    /// in id order make the same flips either way (ryukei 36.F, #1810).
    by_id: bool,
    /// Points [`Cdt::reserve`] holds for [`Cdt::flush`], and every
    /// vertex's and held point's key while it holds any.
    pending: Vec<Point2>,
    seen: HashMap<[u64; 2], u32>,
}

impl Cdt {
    /// The rectangle `[lo, hi]` as two triangles. Its corners are the
    /// vertices 0 to 3, counterclockwise from `lo`.
    pub(crate) fn new(lo: Point2, hi: Point2) -> Self {
        let points = vec![lo, Point2::new(hi.x, lo.y), hi, Point2::new(lo.x, hi.y)];
        let tris = vec![
            Tri {
                v: [0, 1, 2],
                n: [NONE, 1, NONE],
                fixed: [true, false, true],
            },
            Tri {
                v: [0, 2, 3],
                n: [NONE, NONE, 0],
                fixed: [true, true, false],
            },
        ];
        Self {
            points,
            tris,
            touch: vec![0, 0, 0, 1],
            hint: 0,
            turn: 0,
            born: vec![0, 1],
            origin: 0,
            by_id: false,
            pending: Vec::new(),
            seen: HashMap::new(),
        }
    }

    pub(crate) fn point(&self, v: u32) -> Point2 {
        self.points[v as usize]
    }

    pub(crate) fn point_count(&self) -> usize {
        self.points.len()
    }

    pub(crate) fn triangle_count(&self) -> usize {
        self.tris.len()
    }

    /// The corners of a triangle, counterclockwise.
    pub(crate) fn corners(&self, t: u32) -> [u32; 3] {
        self.tris[t as usize].v
    }

    /// The neighbour across the edge opposite corner `i`, or [`NONE`].
    pub(crate) fn neighbour(&self, t: u32, i: usize) -> u32 {
        self.tris[t as usize].n[i]
    }

    /// The triangle `t` was split from (itself for the first two).
    pub(crate) fn origin(&self, t: u32) -> u32 {
        self.born[t as usize]
    }

    /// True when the edge opposite corner `i` is fixed (a rectangle side
    /// or a forced segment).
    pub(crate) fn is_fixed(&self, t: u32, i: usize) -> bool {
        self.tris[t as usize].fixed[i]
    }

    fn orient(&self, a: u32, b: u32, c: u32) -> Sign {
        orient2d(self.point(a), self.point(b), self.point(c))
    }

    fn add_point(&mut self, p: Point2) -> u32 {
        self.points.push(p);
        self.touch.push(NONE);
        (self.points.len() - 1) as u32
    }

    fn set(&mut self, t: u32, tri: Tri) {
        for &v in &tri.v {
            self.touch[v as usize] = t;
        }
        if t as usize == self.tris.len() {
            self.tris.push(tri);
            self.born.push(self.origin);
        } else {
            self.tris[t as usize] = tri;
        }
        self.hint = t;
    }

    /// Points the neighbour `nb`'s link to `old` at `new` instead.
    fn relink(&mut self, nb: u32, old: u32, new: u32) {
        if nb == NONE {
            return;
        }
        let tri = &mut self.tris[nb as usize];
        let j = tri.n.iter().position(|&x| x == old).expect("linked");
        tri.n[j] = new;
    }

    /// Where `p` lies, walking from the last triangle made. `None` when it
    /// is outside the rectangle.
    #[cfg(test)]
    pub(crate) fn locate(&mut self, p: Point2) -> Option<Located> {
        self.locate_from(self.hint, p)
    }

    /// Where `p` lies, walking from triangle `t`.
    pub(crate) fn locate_from(&mut self, mut t: u32, p: Point2) -> Option<Located> {
        // A visibility walk can circle in a constrained triangulation; a
        // walk that runs long gives way to a scan.
        let limit = 4 * self.tris.len() + 16;
        for _ in 0..limit {
            let tri = &self.tris[t as usize];
            self.turn += 1;
            let start = self.turn % 3;
            let mut step = None;
            for k in 0..3 {
                let i = (start + k) % 3;
                let (b, c) = (tri.v[next(i)], tri.v[prev(i)]);
                if orient2d(self.point(b), self.point(c), p) == Sign::Negative {
                    step = Some(tri.n[i]);
                    break;
                }
            }
            match step {
                None => return Some(self.classify(t, p)),
                Some(NONE) => return None,
                Some(n) => t = n,
            }
        }
        (0..self.tris.len() as u32).find_map(|t| {
            let tri = &self.tris[t as usize];
            let outside = (0..3).any(|i| {
                orient2d(self.point(tri.v[next(i)]), self.point(tri.v[prev(i)]), p)
                    == Sign::Negative
            });
            (!outside).then(|| self.classify(t, p))
        })
    }

    /// Where `p` lies in triangle `t`, which holds it.
    fn classify(&self, t: u32, p: Point2) -> Located {
        let tri = &self.tris[t as usize];
        let zero: Vec<usize> = (0..3)
            .filter(|&i| {
                orient2d(self.point(tri.v[next(i)]), self.point(tri.v[prev(i)]), p) == Sign::Zero
            })
            .collect();
        match zero[..] {
            [] => Located::Inside(t),
            [i] => Located::Edge(t, i),
            [i, j] => Located::Vertex(tri.v[3 - i - j]),
            _ => unreachable!("a triangle with no area"),
        }
    }

    /// Inserts `p`, or returns the vertex already there. `None` when `p` is
    /// outside the rectangle.
    pub(crate) fn insert(&mut self, p: Point2) -> Option<u32> {
        self.insert_from(self.hint, p)
    }

    /// Inserts `p`, locating it from triangle `t`.
    pub(crate) fn insert_from(&mut self, t: u32, p: Point2) -> Option<u32> {
        Some(match self.locate_from(t, p)? {
            Located::Vertex(v) => v,
            Located::Inside(t) => {
                let v = self.add_point(p);
                self.split_triangle(t, v);
                v
            }
            Located::Edge(t, i) => {
                let v = self.add_point(p);
                self.split_edge_with(t, i, v);
                v
            }
        })
    }

    /// Holds `p` for [`Cdt::flush`], which inserts every held point at
    /// once, and returns its id then: the vertex already at `p` (or held
    /// for it), or the next id; `None` outside the rectangle, where
    /// [`Cdt::insert`] gives `None`. These are the ids inserting each
    /// point as it comes would give.
    pub(crate) fn reserve(&mut self, p: Point2) -> Option<u32> {
        if !self.holds(p) {
            return None;
        }
        if self.seen.is_empty() {
            self.seen = self.keys();
        }
        let next = (self.points.len() + self.pending.len()) as u32;
        let id = *self.seen.entry(key(p)).or_insert(next);
        if id == next {
            self.pending.push(p);
        }
        Some(id)
    }

    /// The number of points [`Cdt::reserve`] holds.
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Inserts the points [`Cdt::reserve`] holds, in a batch
    /// ([`Cdt::insert_batch`]) or one by one in id order, exactly as
    /// inserting each as it came would have.
    pub(crate) fn flush(&mut self, batch: bool) {
        let points = std::mem::take(&mut self.pending);
        self.seen = HashMap::new();
        if batch {
            self.insert_batch(&points);
        } else {
            for p in points {
                self.insert(p).expect("a held point is in the rectangle");
            }
        }
    }

    /// True when `p` is in the closed rectangle (the test a walk makes).
    fn holds(&self, p: Point2) -> bool {
        let (lo, hi) = (self.points[0], self.points[2]);
        lo.x <= p.x && p.x <= hi.x && lo.y <= p.y && p.y <= hi.y
    }

    /// Every vertex's key.
    fn keys(&self) -> HashMap<[u64; 2], u32> {
        let mut seen = HashMap::with_capacity(self.points.len());
        for (v, &p) in self.points.iter().enumerate() {
            seen.entry(key(p)).or_insert(v as u32);
        }
        seen
    }

    /// Inserts `points` as one batch (ryukei 36.F, #1810). Ids are given
    /// in input order, the way one-by-one [`Cdt::insert`] would give them:
    /// a point exactly equal to a vertex, or to an earlier point of the
    /// batch, gets that one's id, and a point outside the rectangle is
    /// `None`. The points then go in coarse to fine (the bit reversal of
    /// their place in the batch), so each lands among neighbours already
    /// there and the walks stay short, with ties broken by id from here
    /// on: the triangles are the ones inserting in id order would make
    /// with [`Cdt::by_id`] set, numbered differently. Any later
    /// [`Cdt::insert`] gets the next id, as before.
    pub(crate) fn insert_batch(&mut self, points: &[Point2]) -> Vec<Option<u32>> {
        let mut seen = self.keys();
        let first = self.points.len() as u32;
        let ids: Vec<Option<u32>> = points
            .iter()
            .map(|&p| {
                if !self.holds(p) {
                    return None;
                }
                let next = self.points.len() as u32;
                let id = *seen.entry(key(p)).or_insert(next);
                if id == next {
                    self.add_point(p);
                }
                Some(id)
            })
            .collect();
        self.by_id = true;
        let n = self.points.len() - first as usize;
        let bits = usize::BITS - n.saturating_sub(1).leading_zeros();
        for j in 0..(1usize << bits) {
            let r = if bits == 0 {
                0
            } else {
                j.reverse_bits() >> (usize::BITS - bits)
            };
            if r >= n {
                continue;
            }
            // The point `r` cleared of its lowest set bit went in a round
            // before, and is its nearest such neighbour along the batch.
            let near = r & r.wrapping_sub(1);
            let t = match self.touch[first as usize + near] {
                t if r == 0 || t == NONE => self.hint,
                t => t,
            };
            self.insert_at(t, first + r as u32);
        }
        ids
    }

    /// Inserts the pushed vertex `v`, locating it from triangle `t`. `v`
    /// is in the rectangle, and no vertex is at its point.
    fn insert_at(&mut self, t: u32, v: u32) {
        match self.locate_from(t, self.point(v)) {
            Some(Located::Inside(t)) => self.split_triangle(t, v),
            Some(Located::Edge(t, i)) => self.split_edge_with(t, i, v),
            found => unreachable!("a batch point at {found:?}"),
        }
    }

    /// Inserts `p`, which must lie exactly on the edge opposite corner `i`
    /// of triangle `t`, splitting that edge; halves of a fixed edge stay
    /// fixed.
    pub(crate) fn split_edge(&mut self, t: u32, i: usize, p: Point2) -> u32 {
        let tri = &self.tris[t as usize];
        debug_assert_eq!(
            orient2d(self.point(tri.v[next(i)]), self.point(tri.v[prev(i)]), p),
            Sign::Zero
        );
        let v = self.add_point(p);
        self.split_edge_with(t, i, v);
        v
    }

    fn split_triangle(&mut self, t: u32, v: u32) {
        let Tri {
            v: [a, b, c],
            n,
            fixed,
        } = self.tris[t as usize].clone();
        let (t1, t2) = (self.tris.len() as u32, self.tris.len() as u32 + 1);
        self.origin = t;
        self.set(
            t,
            Tri {
                v: [a, b, v],
                n: [t1, t2, n[2]],
                fixed: [false, false, fixed[2]],
            },
        );
        self.set(
            t1,
            Tri {
                v: [b, c, v],
                n: [t2, t, n[0]],
                fixed: [false, false, fixed[0]],
            },
        );
        self.set(
            t2,
            Tri {
                v: [c, a, v],
                n: [t, t1, n[1]],
                fixed: [false, false, fixed[1]],
            },
        );
        self.relink(n[0], t, t1);
        self.relink(n[1], t, t2);
        self.legalize(vec![(t, 2), (t1, 2), (t2, 2)]);
    }

    fn split_edge_with(&mut self, t: u32, i: usize, v: u32) {
        let tri = self.tris[t as usize].clone();
        let (a, b, c) = (tri.v[i], tri.v[next(i)], tri.v[prev(i)]);
        let (nb, nc) = (tri.n[next(i)], tri.n[prev(i)]);
        let (fb, fc) = (tri.fixed[next(i)], tri.fixed[prev(i)]);
        let f = tri.fixed[i];
        let u = tri.n[i];
        let t2 = self.tris.len() as u32;
        let u2 = if u == NONE { NONE } else { t2 + 1 };
        self.origin = t;
        // t becomes [a, b, v] and t2 [a, v, c]; across the edge, u becomes
        // [d, c, v] and u2 [d, v, b].
        self.set(
            t,
            Tri {
                v: [a, b, v],
                n: [u2, t2, nc],
                fixed: [f, false, fc],
            },
        );
        self.set(
            t2,
            Tri {
                v: [a, v, c],
                n: [u, nb, t],
                fixed: [f, fb, false],
            },
        );
        self.relink(nb, t, t2);
        let mut todo = vec![(t, 2), (t2, 1)];
        if u != NONE {
            let ut = self.tris[u as usize].clone();
            let j = ut.n.iter().position(|&x| x == t).expect("linked");
            let d = ut.v[j];
            let (nuc, nub) = (ut.n[next(j)], ut.n[prev(j)]);
            let (fuc, fub) = (ut.fixed[next(j)], ut.fixed[prev(j)]);
            self.origin = u;
            self.set(
                u,
                Tri {
                    v: [d, c, v],
                    n: [t2, u2, nub],
                    fixed: [f, false, fub],
                },
            );
            self.set(
                u2,
                Tri {
                    v: [d, v, b],
                    n: [t, nuc, u],
                    fixed: [f, fuc, false],
                },
            );
            self.relink(nuc, u, u2);
            todo.extend([(u, 2), (u2, 1)]);
        }
        self.legalize(todo);
    }

    /// Flips the edge opposite corner `i` of `t`, which must have a
    /// neighbour. With `t = [a, b, c]` (`a` at corner `i`) and `d` opposite
    /// across `bc`, the triangles become `[a, b, d]` (kept in `t`) and
    /// `[a, d, c]` (kept in the neighbour).
    fn flip(&mut self, t: u32, i: usize) -> u32 {
        let tri = self.tris[t as usize].clone();
        let (a, b, c) = (tri.v[i], tri.v[next(i)], tri.v[prev(i)]);
        let (ntb, ntc) = (tri.n[next(i)], tri.n[prev(i)]);
        let (ftb, ftc) = (tri.fixed[next(i)], tri.fixed[prev(i)]);
        let u = tri.n[i];
        let ut = self.tris[u as usize].clone();
        let j = ut.n.iter().position(|&x| x == t).expect("linked");
        let d = ut.v[j];
        // In u = [d, c, b]: across (b, d) is opposite c, across (d, c)
        // opposite b.
        let (nuc, nub) = (ut.n[next(j)], ut.n[prev(j)]);
        let (fuc, fub) = (ut.fixed[next(j)], ut.fixed[prev(j)]);
        self.set(
            t,
            Tri {
                v: [a, b, d],
                n: [nuc, u, ntc],
                fixed: [fuc, false, ftc],
            },
        );
        self.set(
            u,
            Tri {
                v: [a, d, c],
                n: [nub, ntb, t],
                fixed: [fub, ftb, false],
            },
        );
        self.relink(nuc, u, t);
        self.relink(ntb, t, u);
        u
    }

    /// The vertex across the edge opposite corner `i` of `t`.
    fn across(&self, t: u32, i: usize) -> Option<u32> {
        let u = self.tris[t as usize].n[i];
        if u == NONE {
            return None;
        }
        let ut = &self.tris[u as usize];
        let j = ut.n.iter().position(|&x| x == t).expect("linked");
        Some(ut.v[j])
    }

    /// True when the edge opposite corner `i` of `t` may and should be
    /// flipped: not fixed, the vertex across it is inside `t`'s
    /// circumcircle, and the quadrilateral the two triangles make is
    /// strictly convex, so both triangles the flip makes keep their
    /// orientation. Where the triangulation is Delaunay before an insert
    /// that always holds; across a fixed edge it may not be, and a flip
    /// of a quadrilateral that isn't convex turns a triangle inside out,
    /// after which the flips never end (#370).
    fn illegal(&self, t: u32, i: usize) -> bool {
        let tri = &self.tris[t as usize];
        if tri.fixed[i] {
            return false;
        }
        let Some(d) = self.across(t, i) else {
            return false;
        };
        let (a, b, c) = (
            self.point(tri.v[i]),
            self.point(tri.v[next(i)]),
            self.point(tri.v[prev(i)]),
        );
        let inside = if self.by_id {
            self.incircle_by_id([tri.v[i], tri.v[next(i)], tri.v[prev(i)], d])
        } else {
            incircle(a, b, c, self.point(d))
        };
        let d = self.point(d);
        inside == Sign::Positive
            && orient2d(a, b, d) == Sign::Positive
            && orient2d(a, d, c) == Sign::Positive
    }

    /// `incircle` of four vertices, an exact tie broken by their ids: the
    /// highest id is lifted highest off the paraboloid (a symbolic
    /// perturbation), so the sign is that of its cofactor in the lifted
    /// determinant, `a` → `+orient(b, c, d)`, `b` → `−orient(a, c, d)`,
    /// `c` → `+orient(a, b, d)`, `d` → `−orient(a, b, c)`; where that is
    /// zero (the other three collinear), the next id decides.
    ///
    /// Why it keeps today's triangles (ryukei 36.F, #1810): Lawson's flips
    /// after an insert only ask about edges opposite the new vertex, `a`,
    /// which has the highest id so far. `d` lies across `bc` from it, so
    /// `orient(b, c, d)` is negative: no flip, as a tie never flipped. It
    /// can't be zero, since `d` on circle `abc` and on line `bc` is `b` or
    /// `c`. So inserting in id order decides every flip as before, and with
    /// every tie broken, the Delaunay triangulation of a point set is one
    /// set of triangles whatever the order the points go in.
    pub(crate) fn incircle_by_id(&self, [a, b, c, d]: [u32; 4]) -> Sign {
        let p = |v: u32| self.point(v);
        let exact = incircle(p(a), p(b), p(c), p(d));
        if exact != Sign::Zero {
            return exact;
        }
        let negate = |s: Sign| match s {
            Sign::Positive => Sign::Negative,
            Sign::Negative => Sign::Positive,
            Sign::Zero => Sign::Zero,
        };
        let mut lifted = [
            (a, orient2d(p(b), p(c), p(d))),
            (b, negate(orient2d(p(a), p(c), p(d)))),
            (c, orient2d(p(a), p(b), p(d))),
            (d, negate(orient2d(p(a), p(b), p(c)))),
        ];
        lifted.sort_by_key(|x| std::cmp::Reverse(x.0));
        lifted
            .iter()
            .map(|&(_, s)| s)
            .find(|&s| s != Sign::Zero)
            .unwrap_or(Sign::Zero)
    }

    /// Lawson's flips after inserting a vertex: each entry is an edge
    /// opposite the new vertex.
    fn legalize(&mut self, mut todo: Vec<(u32, usize)>) {
        while let Some((t, i)) = todo.pop() {
            if self.illegal(t, i) {
                let u = self.flip(t, i);
                // The new vertex is corner 0 of both triangles.
                todo.push((t, 0));
                todo.push((u, 0));
            }
        }
    }

    /// Every triangle with `a` as a corner, and `a`'s corner index in it:
    /// round from one side of the rectangle (if `a` is on one) to the
    /// other.
    pub(crate) fn around(&self, a: u32) -> Vec<(u32, usize)> {
        let start = self.touch[a as usize];
        let index = |t: u32| {
            self.tris[t as usize]
                .v
                .iter()
                .position(|&x| x == a)
                .expect("touching")
        };
        let mut out = vec![(start, index(start))];
        fan_step();
        // Counterclockwise: across the edge from a to the next corner.
        let mut t = start;
        loop {
            let i = index(t);
            let n = self.tris[t as usize].n[prev(i)];
            if n == NONE {
                break;
            }
            if n == start {
                return out;
            }
            out.push((n, index(n)));
            fan_step();
            t = n;
        }
        // Reached a side: go clockwise from the start too.
        let mut t = start;
        loop {
            let i = index(t);
            let n = self.tris[t as usize].n[next(i)];
            if n == NONE {
                break;
            }
            out.push((n, index(n)));
            fan_step();
            t = n;
        }
        out
    }

    /// The triangles around `a` in counterclockwise order, with `a`'s
    /// corner index in each, and whether they close up all the way round
    /// (`a` is not on the rectangle's boundary).
    pub(crate) fn fan(&self, a: u32) -> (Vec<(u32, usize)>, bool) {
        let index = |t: u32| {
            self.tris[t as usize]
                .v
                .iter()
                .position(|&x| x == a)
                .expect("touching")
        };
        // Back clockwise to the boundary, if there is one.
        let start = self.touch[a as usize];
        let mut first = start;
        loop {
            let n = self.tris[first as usize].n[next(index(first))];
            if n == NONE {
                break;
            }
            if n == start {
                first = start;
                break;
            }
            first = n;
        }
        let mut out = vec![(first, index(first))];
        let mut t = first;
        loop {
            let n = self.tris[t as usize].n[prev(index(t))];
            if n == NONE {
                return (out, false);
            }
            if n == first {
                return (out, true);
            }
            out.push((n, index(n)));
            t = n;
        }
    }

    /// Flips the unfixed edge between `a` and `b` when the two triangles
    /// on it make a strictly convex quadrilateral. Returns whether it did.
    pub(crate) fn flip_edge(&mut self, a: u32, b: u32) -> bool {
        let Some((t, i)) = self.find_edge(a, b) else {
            return false;
        };
        if self.tris[t as usize].fixed[i] {
            return false;
        }
        let Some(q) = self.across(t, i) else {
            return false;
        };
        let p = self.tris[t as usize].v[i];
        let convex = matches!(
            (self.orient(p, q, a), self.orient(p, q, b)),
            (Sign::Positive, Sign::Negative) | (Sign::Negative, Sign::Positive)
        );
        if convex {
            self.flip(t, i);
        }
        convex
    }

    /// The triangle with the directed edge `a → b`, and the corner the edge
    /// is opposite.
    pub(crate) fn find_edge(&self, a: u32, b: u32) -> Option<(u32, usize)> {
        // Walk both ends' fans, each up to a budget that doubles, so the
        // cost is the smaller fan's: a hub's fan can hold thousands.
        let mut budget = 8;
        loop {
            let mut hit = None;
            let whole = self.walk_around(a, budget, |t, i| {
                let found = self.tris[t as usize].v[next(i)] == b;
                if found {
                    hit = Some((t, prev(i)));
                }
                found
            });
            if hit.is_some() || whole {
                return hit;
            }
            let whole = self.walk_around(b, budget, |t, j| {
                let found = self.tris[t as usize].v[prev(j)] == a;
                if found {
                    hit = Some((t, next(j)));
                }
                found
            });
            if hit.is_some() || whole {
                return hit;
            }
            budget *= 2;
        }
    }

    /// Calls `f` on the triangles around `a`, in [`Self::around`]'s order,
    /// with `a`'s corner index, until `f` returns true or `budget`
    /// triangles are seen. True when the whole fan was seen without `f`
    /// returning true.
    fn walk_around(&self, a: u32, budget: usize, mut f: impl FnMut(u32, usize) -> bool) -> bool {
        let start = self.touch[a as usize];
        let index = |t: u32| {
            self.tris[t as usize]
                .v
                .iter()
                .position(|&x| x == a)
                .expect("touching")
        };
        let mut seen = 1;
        fan_step();
        if f(start, index(start)) {
            return false;
        }
        let mut t = start;
        loop {
            let n = self.tris[t as usize].n[prev(index(t))];
            if n == NONE {
                break;
            }
            if n == start {
                return true;
            }
            if seen == budget {
                return false;
            }
            seen += 1;
            fan_step();
            if f(n, index(n)) {
                return false;
            }
            t = n;
        }
        let mut t = start;
        loop {
            let n = self.tris[t as usize].n[next(index(t))];
            if n == NONE {
                return true;
            }
            if seen == budget {
                return false;
            }
            seen += 1;
            fan_step();
            if f(n, index(n)) {
                return false;
            }
            t = n;
        }
    }

    /// Marks the edge between `a` and `b` fixed on both sides.
    fn fix(&mut self, a: u32, b: u32) {
        for (x, y) in [(a, b), (b, a)] {
            if let Some((t, i)) = self.find_edge(x, y) {
                self.tris[t as usize].fixed[i] = true;
            }
        }
    }

    /// True when the segment `a b` crosses the edge `x y` at a point
    /// inside both.
    fn crosses(&self, [a, b]: [u32; 2], [x, y]: [u32; 2]) -> bool {
        let opposite = |s: Sign, t: Sign| {
            matches!(
                (s, t),
                (Sign::Positive, Sign::Negative) | (Sign::Negative, Sign::Positive)
            )
        };
        opposite(self.orient(a, b, x), self.orient(a, b, y))
            && opposite(self.orient(x, y, a), self.orient(x, y, b))
    }

    /// The edges the segment from `a` to `b` crosses, in order, as vertex
    /// pairs; or where it stops: at the first vertex strictly between `a`
    /// and `b` that lies on it, or at a fixed edge it crosses.
    fn trace(&self, a: u32, b: u32) -> Result<Vec<[u32; 2]>, Stop> {
        let pb = self.point(b);
        let ahead = |x: u32| (self.point(x) - self.point(a)).dot(pb - self.point(a)) > 0.0;
        // The triangle around a the segment leaves through.
        let mut first = None;
        for (t, i) in self.around(a) {
            let tri = &self.tris[t as usize];
            let (x, y) = (tri.v[next(i)], tri.v[prev(i)]);
            let (sx, sy) = (self.orient(a, x, b), self.orient(a, y, b));
            if sx == Sign::Zero && ahead(x) {
                return Err(Stop::Vertex(x));
            }
            if sy == Sign::Zero && ahead(y) {
                return Err(Stop::Vertex(y));
            }
            if sx == Sign::Positive && sy == Sign::Negative {
                first = Some((t, i));
                break;
            }
        }
        let (mut t, i) = first.expect("the segment leaves a");
        let tri = &self.tris[t as usize];
        if tri.fixed[i] {
            return Err(Stop::Fixed([tri.v[next(i)], tri.v[prev(i)]]));
        }
        let mut edge = [tri.v[next(i)], tri.v[prev(i)]];
        let mut out = vec![edge];
        let side = |s: u32| self.orient(a, b, s);
        loop {
            let tri = &self.tris[t as usize];
            let k = (0..3)
                .find(|&k| {
                    let e = [tri.v[next(k)], tri.v[prev(k)]];
                    e == edge || e == [edge[1], edge[0]]
                })
                .expect("edge of t");
            let u = tri.n[k];
            let ut = &self.tris[u as usize];
            let j = ut.n.iter().position(|&x| x == t).expect("linked");
            let s = ut.v[j];
            if s == b {
                return Ok(out);
            }
            match side(s) {
                Sign::Zero => return Err(Stop::Vertex(s)),
                sign => {
                    // Leave through the edge from s to whichever end of the
                    // crossed edge lies on the other side.
                    edge = if side(edge[0]) == sign {
                        [s, edge[1]]
                    } else {
                        [edge[0], s]
                    };
                }
            }
            let k = (0..3)
                .find(|&k| {
                    let e = [ut.v[next(k)], ut.v[prev(k)]];
                    e == edge || e == [edge[1], edge[0]]
                })
                .expect("edge of u");
            if ut.fixed[k] {
                return Err(Stop::Fixed(edge));
            }
            out.push(edge);
            t = u;
        }
    }

    /// Forces the segment between vertices `a` and `b` into the
    /// triangulation as fixed edges, split at any vertex lying on it.
    /// Returns its pieces in order from `a` to `b`. Fails when it crosses
    /// a fixed edge.
    pub(crate) fn insert_segment(&mut self, a: u32, b: u32) -> Result<Vec<[u32; 2]>, Crossing> {
        let mut todo = vec![(a, b)];
        let mut pieces = Vec::new();
        while let Some((a, b)) = todo.pop() {
            if a == b {
                continue;
            }
            if self.find_edge(a, b).is_some() || self.find_edge(b, a).is_some() {
                self.fix(a, b);
                pieces.push([a, b]);
                continue;
            }
            let crossed = match self.trace(a, b) {
                Ok(c) => c,
                Err(Stop::Vertex(v)) => {
                    todo.push((v, b));
                    todo.push((a, v));
                    continue;
                }
                Err(Stop::Fixed(e)) => return Err(Crossing(Some(e))),
            };
            self.flip_out([a, b], crossed)?;
            self.fix(a, b);
            pieces.push([a, b]);
        }
        Ok(pieces)
    }

    /// Sloan's loop: flips each crossed edge whose quadrilateral is convex,
    /// queueing the new diagonal again while it still crosses, then
    /// restores the empty-circle test on the new edges.
    fn flip_out(&mut self, seg: [u32; 2], crossed: Vec<[u32; 2]>) -> Result<(), Crossing> {
        let mut queue: VecDeque<[u32; 2]> = crossed.into();
        let mut made = Vec::new();
        // Each pass over the queue without a flip means no progress.
        let mut stuck = 0;
        while let Some([x, y]) = queue.pop_front() {
            let (t, i) = self.find_edge(x, y).expect("edge exists");
            let p = self.tris[t as usize].v[i];
            let q = self.across(t, i).expect("interior edge");
            // Convex when the diagonal p q separates x and y strictly.
            let convex = matches!(
                (self.orient(p, q, x), self.orient(p, q, y)),
                (Sign::Positive, Sign::Negative) | (Sign::Negative, Sign::Positive)
            );
            if !convex {
                queue.push_back([x, y]);
                stuck += 1;
                if stuck > 2 * queue.len() + 2 {
                    return Err(Crossing(None));
                }
                continue;
            }
            stuck = 0;
            self.flip(t, i);
            if self.crosses(seg, [p, q]) {
                queue.push_back([p, q]);
            } else {
                made.push([p, q]);
            }
        }
        // Restore the empty-circle test on the new edges (but not on the
        // segment itself).
        loop {
            let mut flipped = false;
            for e in &mut made {
                if *e == seg || *e == [seg[1], seg[0]] {
                    continue;
                }
                let Some((t, i)) = self.find_edge(e[0], e[1]) else {
                    continue;
                };
                if self.illegal(t, i) {
                    let p = self.tris[t as usize].v[i];
                    let q = self.across(t, i).expect("interior edge");
                    self.flip(t, i);
                    *e = [p, q];
                    flipped = true;
                }
            }
            if !flipped {
                return Ok(());
            }
        }
    }

    /// Checks every invariant; for tests.
    #[cfg(test)]
    pub(crate) fn validate(&self) {
        for (t, tri) in self.tris.iter().enumerate() {
            let [a, b, c] = tri.v.map(|v| self.point(v));
            assert_eq!(orient2d(a, b, c), Sign::Positive, "triangle {t} not ccw");
            for i in 0..3 {
                let n = tri.n[i];
                let (x, y) = (tri.v[next(i)], tri.v[prev(i)]);
                if n == NONE {
                    assert!(tri.fixed[i], "an open side must be fixed");
                    continue;
                }
                let nt = &self.tris[n as usize];
                let j = nt.n.iter().position(|&m| m == t as u32).expect("symmetric");
                assert_eq!((nt.v[next(j)], nt.v[prev(j)]), (y, x), "shared edge");
                assert_eq!(nt.fixed[j], tri.fixed[i], "fixed on both sides");
            }
        }
        for (v, &t) in self.touch.iter().enumerate() {
            if t != NONE {
                assert!(self.tris[t as usize].v.contains(&(v as u32)));
            }
        }
    }

    /// True when no unfixed edge fails the empty-circle test; for tests.
    #[cfg(test)]
    pub(crate) fn is_delaunay(&self) -> bool {
        (0..self.tris.len() as u32).all(|t| (0..3).all(|i| !self.illegal(t, i)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lcg(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    fn square() -> Cdt {
        Cdt::new(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0))
    }

    #[test]
    fn a_rectangle_is_two_triangles() {
        let c = square();
        c.validate();
        assert_eq!(c.triangle_count(), 2);
        assert_eq!(c.point_count(), 4);
        assert!(c.is_delaunay());
    }

    #[test]
    fn a_hubs_edges_are_found_from_their_rim_ends() {
        // A hub joined to every point of a ring round it: its fan holds
        // them all, so an edge looked for from the hub's side alone walks
        // the whole fan each time (#1602: a domain's segments crossing a
        // fan of 1,800 edges took 0.5 s at 80,000 points).
        let mut c = square();
        let hub = c.insert(Point2::new(0.5, 0.5)).unwrap();
        let n = 2000;
        let rim: Vec<u32> = (0..n)
            .map(|k| {
                let a = core::f64::consts::TAU * k as f64 / n as f64;
                let p = Point2::new(
                    0.5 + 0.4 * crate::math::cos(a),
                    0.5 + 0.4 * crate::math::sin(a),
                );
                c.insert(p).unwrap()
            })
            .collect();
        FAN_STEPS.with(|s| s.set(0));
        for &x in &rim {
            assert!(c.find_edge(hub, x).is_some() || c.find_edge(x, hub).is_some());
        }
        let steps = FAN_STEPS.with(|s| s.get());
        assert!(steps < 64 * n as u64, "{steps} fan steps for {n} edges");
        // Every directed edge is found, in its triangle, opposite its corner.
        for t in 0..c.triangle_count() as u32 {
            let v = c.corners(t);
            for k in 0..3 {
                assert_eq!(c.find_edge(v[next(k)], v[prev(k)]), Some((t, k)));
            }
        }
    }

    #[test]
    fn random_points_are_delaunay() {
        let mut c = square();
        let mut seed = 7;
        for _ in 0..500 {
            let p = Point2::new(lcg(&mut seed), lcg(&mut seed));
            c.insert(p).unwrap();
        }
        c.validate();
        assert!(c.is_delaunay());
        // 504 points, 4 on the hull: 2n - h - 2 triangles.
        assert_eq!(c.triangle_count(), 2 * 504 - 4 - 2);
    }

    #[test]
    fn grid_points_are_cocircular_and_collinear() {
        let mut c = square();
        for i in 0..=10 {
            for j in 0..=10 {
                c.insert(Point2::new(f64::from(i) / 10.0, f64::from(j) / 10.0))
                    .unwrap();
            }
        }
        c.validate();
        assert!(c.is_delaunay());
        // The corners were already there: 121 points, 40 on the hull.
        assert_eq!(c.point_count(), 121);
        assert_eq!(c.triangle_count(), 2 * 121 - 40 - 2);
    }

    #[test]
    fn duplicates_and_outside_points() {
        let mut c = square();
        let a = c.insert(Point2::new(0.5, 0.5)).unwrap();
        assert_eq!(c.insert(Point2::new(0.5, 0.5)), Some(a));
        assert_eq!(c.insert(Point2::new(1.0, 1.0)), Some(2));
        assert_eq!(c.insert(Point2::new(1.5, 0.5)), None);
        // Distinct by one ulp is distinct.
        let b = c.insert(Point2::new(0.5f64.next_up(), 0.5)).unwrap();
        assert_ne!(a, b);
        c.validate();
    }

    #[test]
    fn segments_become_fixed_edges() {
        let mut c = square();
        let mut seed = 11;
        for _ in 0..200 {
            c.insert(Point2::new(lcg(&mut seed), lcg(&mut seed)))
                .unwrap();
        }
        // A polygon through some of the points: a star around the centre.
        let centre = Point2::new(0.5, 0.5);
        let mut ring: Vec<u32> = (0..12)
            .map(|k| {
                let a = f64::from(k) * core::f64::consts::TAU / 12.0;
                let r = if k % 2 == 0 { 0.4 } else { 0.15 };
                let (s, co) = crate::math::sin_cos(a);
                c.insert(Point2::new(centre.x + r * co, centre.y + r * s))
                    .unwrap()
            })
            .collect();
        ring.push(ring[0]);
        for w in ring.windows(2) {
            c.insert_segment(w[0], w[1]).unwrap();
        }
        c.validate();
        assert!(c.is_delaunay(), "constrained Delaunay");
        for w in ring.windows(2) {
            let (t, i) = c.find_edge(w[0], w[1]).expect("segment present");
            assert!(c.is_fixed(t, i));
        }
    }

    #[test]
    fn segments_split_at_vertices_on_them() {
        let mut c = square();
        let p = |x: f64, y: f64| Point2::new(x, y);
        let a = c.insert(p(0.1, 0.1)).unwrap();
        let mid = c.insert(p(0.5, 0.5)).unwrap();
        let b = c.insert(p(0.9, 0.9)).unwrap();
        c.insert(p(0.3, 0.7)).unwrap();
        c.insert(p(0.7, 0.3)).unwrap();
        assert_eq!(c.insert_segment(a, b).unwrap(), [[a, mid], [mid, b]]);
        c.validate();
        assert!(c.find_edge(a, mid).or(c.find_edge(mid, a)).is_some());
        assert!(c.find_edge(mid, b).or(c.find_edge(b, mid)).is_some());
        // And a segment along the rectangle's diagonal through the corners.
        c.insert_segment(0, 2).unwrap();
        c.validate();
    }

    #[test]
    fn crossing_a_fixed_edge_fails() {
        let mut c = square();
        let p = |x: f64, y: f64| Point2::new(x, y);
        let a = c.insert(p(0.1, 0.5)).unwrap();
        let b = c.insert(p(0.9, 0.5)).unwrap();
        let x = c.insert(p(0.5, 0.1)).unwrap();
        let y = c.insert(p(0.5, 0.9)).unwrap();
        c.insert_segment(a, b).unwrap();
        let Err(Crossing(Some(hit))) = c.insert_segment(x, y) else {
            panic!("the segment crosses a b");
        };
        assert!(hit == [a, b] || hit == [b, a]);
    }

    #[test]
    fn long_thin_holes_and_near_duplicates() {
        // A thin slot: two long parallel segments 1e-9 apart, with
        // points along them that are almost collinear.
        let mut c = Cdt::new(Point2::new(-1.0, -1.0), Point2::new(11.0, 1.0));
        let mut top = Vec::new();
        let mut bottom = Vec::new();
        for k in 0..=100 {
            let x = f64::from(k) / 10.0;
            let wobble = if k % 3 == 0 { 1e-15 } else { 0.0 };
            top.push(c.insert(Point2::new(x, 1e-9 + wobble)).unwrap());
            bottom.push(c.insert(Point2::new(x, -wobble)).unwrap());
        }
        for w in top.windows(2).chain(bottom.windows(2)) {
            c.insert_segment(w[0], w[1]).unwrap();
        }
        c.insert_segment(top[0], bottom[0]).unwrap();
        c.insert_segment(top[100], bottom[100]).unwrap();
        c.validate();
        assert!(c.is_delaunay());
        // A long segment across many points at once.
        let mut d = square();
        let mut seed = 3;
        for _ in 0..300 {
            d.insert(Point2::new(lcg(&mut seed), lcg(&mut seed)))
                .unwrap();
        }
        d.insert_segment(0, 2).unwrap();
        d.validate();
        assert!(d.is_delaunay());
        // Crossing it fails, and changes nothing.
        let before = d.clone();
        assert!(matches!(d.insert_segment(1, 3), Err(Crossing(Some(_)))));
        assert_eq!(d.tris, before.tris);
    }

    #[test]
    fn splitting_edges_keeps_fixed_halves() {
        let mut c = square();
        // The bottom side, 0 → 1, is fixed: split it in the middle.
        let (t, i) = c.find_edge(0, 1).unwrap();
        let m = c.split_edge(t, i, Point2::new(0.5, 0.0));
        c.validate();
        let (t, i) = c.find_edge(0, m).unwrap();
        assert!(c.is_fixed(t, i));
        // An interior edge: a fresh square's diagonal 0 → 2.
        let mut c = square();
        let (t, i) = c.find_edge(0, 2).unwrap();
        let d = c.split_edge(t, i, Point2::new(0.5, 0.5));
        c.validate();
        assert!(c.is_delaunay());
        assert_eq!(c.locate(Point2::new(0.5, 0.5)), Some(Located::Vertex(d)));
    }

    #[test]
    fn random_segments_keep_every_invariant() {
        let mut c = square();
        let mut seed = 5;
        let mut ids = Vec::new();
        // Coordinates on a coarse grid, so collinear and cocircular cases
        // are common.
        let mut grid = || f64::from((lcg(&mut seed) * 16.0) as u32) / 16.0;
        for _ in 0..150 {
            ids.push(c.insert(Point2::new(grid(), grid())).unwrap());
        }
        let mut fixed = 0;
        for k in 0..200 {
            let (a, b) = (ids[(k * 7) % ids.len()], ids[(k * 13 + 5) % ids.len()]);
            if c.insert_segment(a, b).is_ok() {
                fixed += 1;
            }
            c.validate();
        }
        assert!(fixed > 20);
        assert!(c.is_delaunay());
    }

    #[test]
    fn fans_and_flips() {
        let mut c = square();
        let m = c.insert(Point2::new(0.5, 0.5)).unwrap();
        let (fan, closed) = c.fan(m);
        assert!(closed);
        assert_eq!(fan.len(), 4);
        // Counterclockwise: each triangle shares its next corner with the
        // following one, where it is the last corner.
        for w in fan.windows(2) {
            let (a, b) = (c.corners(w[0].0), c.corners(w[1].0));
            assert_eq!(a[next(w[0].1)], b[prev(w[1].1)]);
        }
        let (fan, closed) = c.fan(0);
        assert!(!closed && fan.len() == 2);
        // The edge from the centre to a corner is between two triangles
        // whose quadrilateral is a triangle: not strictly convex.
        assert!(!c.flip_edge(m, 0));
        c.validate();
    }

    #[test]
    fn the_same_inputs_give_the_same_triangles() {
        let build = || {
            let mut c = square();
            let mut seed = 99;
            let mut ids = Vec::new();
            for _ in 0..300 {
                ids.push(
                    c.insert(Point2::new(lcg(&mut seed), lcg(&mut seed)))
                        .unwrap(),
                );
            }
            for w in ids.windows(2).step_by(7) {
                let _ = c.insert_segment(w[0], w[1]);
            }
            (0..c.triangle_count() as u32)
                .map(|t| c.corners(t))
                .collect::<Vec<_>>()
        };
        assert_eq!(build(), build());
    }

    /// The grid's points and a seeded scatter with segments, built in id
    /// order (ryukei 36.F, #1810).
    fn grid_and_scatter(by_id: bool) -> Vec<Cdt> {
        let mut grid = square();
        grid.by_id = by_id;
        for i in 0..9 {
            for j in 0..9 {
                grid.insert(Point2::new(f64::from(i) / 8.0, f64::from(j) / 8.0))
                    .unwrap();
            }
        }
        let mut scatter = square();
        scatter.by_id = by_id;
        let mut seed = 2035;
        let ids: Vec<u32> = (0..2000)
            .map(|_| {
                scatter
                    .insert(Point2::new(lcg(&mut seed), lcg(&mut seed)))
                    .unwrap()
            })
            .collect();
        for w in ids.windows(2).step_by(11) {
            let _ = scatter.insert_segment(w[0], w[1]);
        }
        vec![grid, scatter]
    }

    /// ryukei 36.F (#1810): points inserted in id order make the same
    /// flips whether an exact tie is broken by id or never flips, so the
    /// triangles, their corners and their slots are all the same.
    #[test]
    fn in_order_ties_are_ties_by_id() {
        for (plain, by_id) in grid_and_scatter(false).iter().zip(&grid_and_scatter(true)) {
            by_id.validate();
            assert_eq!(plain.tris, by_id.tris);
            assert_eq!(plain.points, by_id.points);
        }
    }

    /// ryukei 36.F (#1810): the unit square's four corners, cocircular,
    /// asked in several orders. A tie goes the way the
    /// highest id's cofactor says: `a` → `+orient(b, c, d)`, `b` →
    /// `−orient(a, c, d)`, `c` → `+orient(a, b, d)`, `d` →
    /// `−orient(a, b, c)`.
    #[test]
    fn a_tie_by_id_follows_the_highest_id() {
        let mut c = square();
        // Ids 0-3 are the square's corners: (0,0) (1,0) (1,1) (0,1).
        assert_eq!(
            incircle(c.point(0), c.point(1), c.point(2), c.point(3)),
            Sign::Zero
        );
        c.by_id = true;
        // d (3) highest: outside, no flip.
        assert_eq!(c.incircle_by_id([0, 1, 2, 3]), Sign::Negative);
        // a (3) highest of [3, 0, 1, 2]: orient(0, 1, 2) is +.
        assert_eq!(c.incircle_by_id([3, 0, 1, 2]), Sign::Positive);
        // b (3) highest of [0, 3, 1, 2]: −orient(0, 1, 2) is −.
        assert_eq!(c.incircle_by_id([0, 3, 1, 2]), Sign::Negative);
        // c (3) highest of [1, 2, 3, 0]: +orient(1, 2, 0) is +.
        assert_eq!(c.incircle_by_id([1, 2, 3, 0]), Sign::Positive);
        // Off a tie, the exact sign.
        let v = c.insert(Point2::new(0.5, 0.5)).unwrap();
        assert_eq!(c.incircle_by_id([0, 1, 2, v]), Sign::Positive);
    }

    /// Every triangle as its corners from the least id, with its fixed
    /// edges, sorted: the triangulation whatever its slots.
    fn tri_set(c: &Cdt) -> Vec<([u32; 3], [bool; 3])> {
        let mut set: Vec<_> = c
            .tris
            .iter()
            .map(|t| {
                let k = (0..3).min_by_key(|&i| t.v[i]).unwrap();
                let r = [k, next(k), prev(k)];
                (r.map(|i| t.v[i]), r.map(|i| t.fixed[i]))
            })
            .collect();
        set.sort_unstable();
        set
    }

    /// The batch test's inputs: points with 50 exact duplicates and 10
    /// outside the square mixed in, and the runs to join as segments.
    fn batch_inputs() -> Vec<(Vec<Point2>, Vec<std::ops::Range<usize>>)> {
        let mut seed = 1810;
        let random: Vec<Point2> = (0..2000)
            .map(|_| Point2::new(lcg(&mut seed), lcg(&mut seed)))
            .collect();
        let grid: Vec<Point2> = (0..81)
            .map(|k| Point2::new(f64::from(k / 9) / 8.0, f64::from(k % 9) / 8.0))
            .collect();
        // A long piece's boundary: four lines of 150, cocircular in runs.
        let (x0, x1, y0, y1) = (0.0625, 0.9375, 0.4375, 0.5625);
        let mut lines = Vec::new();
        for k in 0..150 {
            let s = f64::from(k) / 150.0;
            lines.push(Point2::new(x0 + s * (x1 - x0), y0));
        }
        for k in 0..150 {
            let s = f64::from(k) / 150.0;
            lines.push(Point2::new(x1, y0 + s * (y1 - y0)));
        }
        for k in 0..150 {
            let s = f64::from(k) / 150.0;
            lines.push(Point2::new(x1 - s * (x1 - x0), y1));
        }
        for k in 0..150 {
            let s = f64::from(k) / 150.0;
            lines.push(Point2::new(x0, y1 - s * (y1 - y0)));
        }
        let runs = vec![0..2000, 0..0, 0..600];
        [random, grid, lines]
            .into_iter()
            .zip(runs)
            .map(|(mut points, run)| {
                let n = points.len();
                for k in 0..50 {
                    let p = points[(k * 37) % n];
                    let p = if k % 5 == 0 {
                        Point2::new(p.x, -0.0 * p.y)
                    } else {
                        p
                    };
                    points.insert((k * 53 + 7) % points.len(), p);
                }
                for k in 0..10 {
                    let off = Point2::new(1.0 + (k + 1) as f64 / 16.0, 0.5);
                    let off = if k % 2 == 0 {
                        Point2::new(0.5, -off.x + 1.0)
                    } else {
                        off
                    };
                    points.insert((k * 97 + 3) % points.len(), off);
                }
                (points, vec![run])
            })
            .collect()
    }

    /// ryukei 36.F (#1810): a batch inserted coarse to fine gets the ids
    /// and the triangles one-by-one insertion with ties by id gets, before
    /// segments and after.
    #[test]
    fn a_batch_is_the_in_order_triangulation() {
        for (points, runs) in batch_inputs() {
            let mut one = square();
            one.by_id = true;
            let ids: Vec<Option<u32>> = points.iter().map(|&p| one.insert(p)).collect();
            assert_eq!(ids.iter().filter(|id| id.is_none()).count(), 10);
            let mut batch = square();
            assert_eq!(batch.insert_batch(&points), ids);
            batch.validate();
            assert_eq!(batch.points, one.points);
            assert_eq!(tri_set(&batch), tri_set(&one));
            assert_eq!(
                batch.insert(Point2::new(0.123, 0.456)),
                Some(one.points.len() as u32)
            );
            one.insert(Point2::new(0.123, 0.456));
            // The runs' consecutive points as segments, every 11th for the
            // scatter, every one along the lines.
            let seen = one.keys();
            for run in runs {
                let step = if run.len() > 1000 { 11 } else { 1 };
                let run: Vec<u32> = points[run]
                    .iter()
                    .filter(|&&p| one.holds(p))
                    .map(|&p| seen[&key(p)])
                    .collect();
                for w in run.windows(2).step_by(step) {
                    if w[0] != w[1] {
                        assert_eq!(
                            one.insert_segment(w[0], w[1]).is_ok(),
                            batch.insert_segment(w[0], w[1]).is_ok()
                        );
                    }
                }
            }
            batch.validate();
            assert_eq!(tri_set(&batch), tri_set(&one));
        }
    }

    /// ryukei 36.F (#1810): the grid's points in id order, reversed and
    /// shuffled give the one triangulation with ties by id; without, the
    /// reverse order gives another.
    #[test]
    fn ties_by_id_make_the_order_not_matter() {
        let order = |by_id: bool, order: &[u32]| {
            let mut c = square();
            for k in 0..81 {
                c.add_point(Point2::new(f64::from(k / 9) / 8.0, f64::from(k % 9) / 8.0));
            }
            // The grid's corners are the square's: inserting them again
            // finds no new point, so they're left out.
            c.by_id = by_id;
            for &v in order {
                let p = c.point(v);
                let corner = (p.x == 0.0 || p.x == 1.0) && (p.y == 0.0 || p.y == 1.0);
                if !corner {
                    c.insert_at(c.hint, v);
                }
            }
            c.validate();
            tri_set(&c)
        };
        let ids: Vec<u32> = (4..85).collect();
        let reverse: Vec<u32> = ids.iter().rev().copied().collect();
        let mut shuffled = ids.clone();
        let mut seed = 36;
        for k in (1..shuffled.len()).rev() {
            shuffled.swap(k, (lcg(&mut seed) * (k + 1) as f64) as usize % (k + 1));
        }
        let want = order(true, &ids);
        assert_eq!(order(true, &reverse), want);
        assert_eq!(order(true, &shuffled), want);
        assert_ne!(order(false, &reverse), order(false, &ids));
    }
}
