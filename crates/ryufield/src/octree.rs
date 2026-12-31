//! The octree (design 1480, "The evaluator"): from a cube over the
//! field's box, each cell's interval proves it empty (low end above
//! zero), full (high end below zero), or leaves it mixed, and mixed cells
//! split until they are one resolution across.
//!
//! Levels are walked one at a time. A level's cells are judged in
//! parallel and gathered in order, and each mixed cell's eight children
//! are appended in octant order, so every level is in Morton order and
//! every result is the same on one thread or many. A level is refused
//! whole before it starts when it would pass the `Work`'s budget, so the
//! refusal is deterministic too.

use crate::error::FieldError;
use crate::eval;
use crate::node::Node;
use crate::tape::{Choice, Tape};
use rayon::prelude::*;
use ryukei::interval::Interval;
use ryukei::work::Work;
use std::sync::Arc;

/// The finest resolution a field body may have: one micrometre (design
/// 1480, "Precision").
pub const MIN_RESOLUTION: f64 = 1e-6;

/// The most octree levels: leaf coordinates fit 21 bits a side, which the
/// mesher packs three to a `u64`.
pub const MAX_DEPTH: u32 = 20;

/// Levels below the resolution [`Field::confirm`] splits a leaf whose
/// corners agree, to prove it holds no surface: an eighth of a cell.
pub const CONFIRM_LEVELS: u32 = 3;

/// A compiled field over its box, at a resolution.
#[derive(Clone, Debug)]
pub struct Field {
    tape: Arc<Tape>,
    origin: [f64; 3],
    resolution: f64,
    depth: u32,
}

/// What a cell's interval proves.
#[derive(Clone, Debug)]
enum Verdict {
    Empty,
    Full,
    /// Mixed, with the tape for its children when this cell decided a
    /// `Min` or `Max` (else they share the parent's).
    Mixed(Option<Arc<Tape>>),
}

/// A field's octree: its mixed leaves in Morton order, and counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Classified {
    /// Each mixed leaf's corner of least coordinates, in leaf units.
    pub leaves: Vec<[u32; 3]>,
    /// Each mixed leaf's tape, as the walk shortened it: it gives the
    /// field's own bits anywhere in the leaf's closed box.
    pub tapes: Vec<Arc<Tape>>,
    /// How many leaf-sized cells the full cells hold.
    pub full: u128,
    /// Cells judged, which is what the budget counts.
    pub spent: u64,
    /// The mixed cells of the [`TAPE_LEVELS`] lowest levels, each with
    /// the tape its children got, sorted by [`cell_key`]: `upper[0]` is
    /// the leaves', `upper[k]` the cells `k` levels above them.
    pub upper: Vec<Vec<(u64, Arc<Tape>)>>,
}

/// How far a solid's moments can be from its mesh's ([`Field::doubt`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Doubt {
    /// The mixed leaves' volume times each's furthest distance, summed.
    pub first: f64,
    /// The same by the distance squared.
    pub second: f64,
    /// The furthest any point of the solid can be: the furthest corner of
    /// the mixed leaves' box, which holds the solid, since its outermost
    /// cells are mixed.
    pub reach: f64,
}

/// Levels whose mixed cells [`Classified::upper`] keeps: a stencil or a
/// triangle up to eight leaves wide finds a short tape.
pub const TAPE_LEVELS: u32 = 4;

/// How many cells the grid is grown beyond its tree's box on every side:
/// two for clearance, and the golden section's smaller part `(3 - sqrt 5)/2`
/// so no corner falls on a plane a whole number (or a short fraction) of
/// cells from the box, where a distance is zero within rounding and its
/// sign uncertain (ryufield 1.C).
pub const GRID_OFFSET: f64 = 2.381_966_011_250_105;

/// A cell's coordinates in its level's grid as one key (21 bits each, as
/// `MAX_DEPTH` allows).
fn cell_key(c: [u32; 3]) -> u64 {
    (u64::from(c[0]) << 42) | (u64::from(c[1]) << 21) | u64::from(c[2])
}

/// A volume with a certified bound: the true volume is within `bound` of
/// `value` (as `ryukei::measure::Value::Bounded`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub value: f64,
    pub bound: f64,
}

impl Field {
    /// `node` compiled over its box at `resolution` metres. The box is
    /// the node's bounds grown by two resolutions, and the field is
    /// clipped to it, so a body is always closed.
    pub fn new(node: &Node, resolution: f64) -> Result<Self, FieldError> {
        if !(resolution.is_finite() && resolution >= MIN_RESOLUTION) {
            return Err(FieldError::InvalidResolution { resolution });
        }
        node.check()?;
        let b = node.bounds()?.grown(GRID_OFFSET * resolution);
        let b = if b.is_empty() {
            // Nothing inside: a box of one cell, clipped to nothing.
            crate::node::Aabb {
                min: [0.0; 3],
                max: [resolution; 3],
            }
        } else {
            b
        };
        let side = (0..3).map(|a| b.max[a] - b.min[a]).fold(0.0f64, f64::max);
        let mut depth = 0u32;
        let mut cover = resolution;
        while cover < side {
            cover *= 2.0;
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(FieldError::TooDeep { depth });
            }
        }
        let tape = Tape::compile_clipped(node, b.min, b.max);
        Ok(Self {
            tape: Arc::new(tape),
            origin: b.min,
            resolution,
            depth,
        })
    }

    pub fn tape(&self) -> &Arc<Tape> {
        &self.tape
    }

    pub fn resolution(&self) -> f64 {
        self.resolution
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    pub fn origin(&self) -> [f64; 3] {
        self.origin
    }

    /// Leaves a side.
    pub fn cells(&self) -> u32 {
        1 << self.depth
    }

    /// The position of the leaf-grid point `i` along axis `a`: the one
    /// formula every cell corner, sample and vertex uses, so cells that
    /// share a corner share its bits.
    #[inline]
    pub fn at(&self, a: usize, i: u32) -> f64 {
        self.origin[a] + f64::from(i) * self.resolution
    }

    /// The box of the leaf `c`: a hidden leaf's, for a report.
    pub fn leaf_box(&self, c: [u32; 3]) -> crate::node::Aabb {
        let b = self.cell_box(self.depth, c);
        crate::node::Aabb {
            min: [b[0].lo(), b[1].lo(), b[2].lo()],
            max: [b[0].hi(), b[1].hi(), b[2].hi()],
        }
    }

    /// The box of the cell at `level` with coordinates `c` in that
    /// level's grid.
    fn cell_box(&self, level: u32, c: [u32; 3]) -> [Interval; 3] {
        let shift = self.depth - level;
        [0, 1, 2].map(|a| {
            let lo = c[a] << shift;
            let hi = (c[a] + 1) << shift;
            Interval::new(self.at(a, lo), self.at(a, hi)).expect("increasing")
        })
    }

    fn judge(
        &self,
        tape: &Tape,
        b: [Interval; 3],
        regs: &mut Vec<Interval>,
        ch: &mut Vec<Choice>,
    ) -> Verdict {
        let v = eval::interval(tape, b, regs, ch);
        if v.lo() > 0.0 {
            Verdict::Empty
        } else if v.hi() < 0.0 {
            Verdict::Full
        } else {
            Verdict::Mixed(tape.simplify(ch).map(Arc::new))
        }
    }

    /// The octree, under `work`'s cancel and budget (cells judged).
    pub fn classify(&self, work: &Work) -> Result<Classified, FieldError> {
        let budget = work.budget().unwrap_or(u64::MAX);
        let mut frontier: Vec<([u32; 3], Arc<Tape>)> = vec![([0; 3], Arc::clone(&self.tape))];
        let mut out = Classified {
            leaves: Vec::new(),
            tapes: Vec::new(),
            full: 0,
            spent: 0,
            upper: Vec::new(),
        };
        for level in 0..=self.depth {
            if frontier.is_empty() {
                break;
            }
            let n = frontier.len() as u64;
            if out.spent.saturating_add(n) > budget {
                return Err(FieldError::BudgetExceeded {
                    spent: out.spent,
                    budget,
                });
            }
            let verdicts: Vec<Verdict> = frontier
                .par_iter()
                .map_init(
                    || (Vec::new(), Vec::new()),
                    |(regs, ch), (c, tape)| {
                        if work.cancelled() {
                            return Err(FieldError::Cancelled);
                        }
                        Ok(self.judge(tape, self.cell_box(level, *c), regs, ch))
                    },
                )
                .collect::<Result<_, _>>()?;
            out.spent += n;
            let leaf_units = 1u128 << (3 * (self.depth - level));
            let mut next = Vec::new();
            let mut kept = Vec::new();
            for ((c, tape), v) in frontier.into_iter().zip(verdicts) {
                match v {
                    Verdict::Empty => {}
                    Verdict::Full => out.full += leaf_units,
                    Verdict::Mixed(small) if level == self.depth => {
                        out.leaves.push(c);
                        out.tapes.push(small.unwrap_or(tape));
                    }
                    Verdict::Mixed(small) => {
                        let t = small.unwrap_or(tape);
                        if self.depth - level < TAPE_LEVELS {
                            kept.push((cell_key(c), Arc::clone(&t)));
                        }
                        for k in 0..8u32 {
                            let child = [0, 1, 2].map(|a| c[a] * 2 + ((k >> a) & 1));
                            next.push((child, Arc::clone(&t)));
                        }
                    }
                }
            }
            if self.depth - level < TAPE_LEVELS && level < self.depth {
                kept.sort_unstable_by_key(|x| x.0);
                out.upper.push(kept);
            }
            frontier = next;
        }
        let mut leaves: Vec<(u64, Arc<Tape>)> = out
            .leaves
            .iter()
            .zip(&out.tapes)
            .map(|(l, t)| (cell_key(*l), Arc::clone(t)))
            .collect();
        leaves.sort_unstable_by_key(|x| x.0);
        out.upper.push(leaves);
        out.upper.reverse();
        Ok(out)
    }

    /// A tape that gives the field's bits at every point of `[lo, hi]`:
    /// the deepest kept mixed cell's whose closed box holds it, else the
    /// field's own.
    pub fn tape_for<'a>(&'a self, c: &'a Classified, lo: [f64; 3], hi: [f64; 3]) -> &'a Arc<Tape> {
        let mid = [0, 1, 2].map(|a| lo[a] + (hi[a] - lo[a]) / 2.0);
        let n = f64::from(self.cells());
        let leaf = [0, 1, 2].map(|a| ((mid[a] - self.origin[a]) / self.resolution).floor());
        if leaf.iter().any(|&x| !(x >= 0.0 && x < n)) {
            return &self.tape;
        }
        let leaf = leaf.map(|x| x as u32);
        for (up, level) in c.upper.iter().enumerate() {
            let at = leaf.map(|x| x >> up);
            let Ok(k) = level.binary_search_by_key(&cell_key(at), |x| x.0) else {
                continue;
            };
            let b = self.cell_box(self.depth - up as u32, at);
            if (0..3).all(|a| b[a].lo() <= lo[a] && hi[a] <= b[a].hi()) {
                return &level[k].1;
            }
        }
        &self.tape
    }

    /// The certified volume of a classification: at least the full
    /// cells', at most that plus the mixed leaves'.
    pub fn volume(&self, c: &Classified) -> Volume {
        let cell = self.resolution * self.resolution * self.resolution;
        let lo = c.full as f64 * cell;
        let hi = (c.full + c.leaves.len() as u128) as f64 * cell;
        Volume {
            value: lo + (hi - lo) / 2.0,
            bound: (hi - lo) / 2.0,
        }
    }

    /// How far the solid can be from its mesh, about `p`: the two differ
    /// only inside the mixed leaves, each by at most its whole cell. Only
    /// `+ - * /` and `sqrt`, in the leaves' order: the same bits everywhere.
    pub fn doubt(&self, c: &Classified, p: [f64; 3]) -> Doubt {
        let cell = self.resolution * self.resolution * self.resolution;
        let (mut first, mut second) = (0.0, 0.0);
        let (mut lo, mut hi) = ([u32::MAX; 3], [0u32; 3]);
        for leaf in &c.leaves {
            let mut far = 0.0;
            for a in 0..3 {
                lo[a] = lo[a].min(leaf[a]);
                hi[a] = hi[a].max(leaf[a] + 1);
                let d = (self.at(a, leaf[a]) - p[a])
                    .abs()
                    .max((self.at(a, leaf[a] + 1) - p[a]).abs());
                far += d * d;
            }
            first += cell * far.sqrt();
            second += cell * far;
        }
        let mut reach = 0.0;
        if !c.leaves.is_empty() {
            for a in 0..3 {
                let d = (self.at(a, lo[a]) - p[a])
                    .abs()
                    .max((self.at(a, hi[a]) - p[a]).abs());
                reach += d * d;
            }
        }
        // The sums' own rounding: far below this for any count of leaves.
        const ROUNDING: f64 = 1.0 + 1e-6;
        Doubt {
            first: first * ROUNDING,
            second: second * ROUNDING,
            reach: reach.sqrt() * ROUNDING,
        }
    }

    /// Whether the leaf-sized cell `c` (leaf coordinates) lies in a cell
    /// the octree proved: `Some(true)` full, `Some(false)` empty (also
    /// for cells outside the grid, which the clip makes empty), `None`
    /// for a mixed leaf. Walks down from the root with the same boxes
    /// and tapes [`Field::classify`] used, so it agrees with it.
    pub fn proven(
        &self,
        c: [i64; 3],
        regs: &mut Vec<Interval>,
        ch: &mut Vec<Choice>,
    ) -> Option<bool> {
        let n = i64::from(self.cells());
        if c.iter().any(|&x| x < 0 || x >= n) {
            return Some(false);
        }
        let c = c.map(|x| x as u32);
        let mut tape = Arc::clone(&self.tape);
        for level in 0..=self.depth {
            let at = c.map(|x| x >> (self.depth - level));
            match self.judge(&tape, self.cell_box(level, at), regs, ch) {
                Verdict::Empty => return Some(false),
                Verdict::Full => return Some(true),
                Verdict::Mixed(small) => {
                    if let Some(s) = small {
                        tape = s;
                    }
                }
            }
        }
        None
    }

    /// Whether the mixed leaf `c`, whose corners all have sign `inside`,
    /// is proven to hold no surface: split [`CONFIRM_LEVELS`] levels
    /// below the resolution, every piece must be proven that same sign.
    /// A leaf left mixed only because its interval was too wide passes;
    /// one hiding a feature smaller than the resolution doesn't.
    pub fn confirm(
        &self,
        c: [u32; 3],
        inside: bool,
        regs: &mut Vec<Interval>,
        ch: &mut Vec<Choice>,
    ) -> bool {
        // The leaf's own tape, as the walk made it.
        let mut tape = Arc::clone(&self.tape);
        for level in 0..=self.depth {
            let at = c.map(|x| x >> (self.depth - level));
            match self.judge(&tape, self.cell_box(level, at), regs, ch) {
                Verdict::Empty => return !inside,
                Verdict::Full => return inside,
                Verdict::Mixed(Some(s)) => tape = s,
                Verdict::Mixed(None) => {}
            }
        }
        self.confirm_below(&tape, c, [0; 3], 0, inside, regs, ch)
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_below(
        &self,
        tape: &Arc<Tape>,
        leaf: [u32; 3],
        sub: [u32; 3],
        level: u32,
        inside: bool,
        regs: &mut Vec<Interval>,
        ch: &mut Vec<Choice>,
    ) -> bool {
        if level == CONFIRM_LEVELS {
            return false;
        }
        let n = f64::from(1u32 << (level + 1));
        for k in 0..8u32 {
            let s = [0, 1, 2].map(|a| sub[a] * 2 + ((k >> a) & 1));
            let b = [0, 1, 2].map(|a| {
                let lo =
                    self.origin[a] + (f64::from(leaf[a]) + f64::from(s[a]) / n) * self.resolution;
                let hi = self.origin[a]
                    + (f64::from(leaf[a]) + f64::from(s[a] + 1) / n) * self.resolution;
                Interval::new(lo, hi).expect("increasing")
            });
            let ok = match self.judge(tape, b, regs, ch) {
                Verdict::Empty => !inside,
                Verdict::Full => inside,
                Verdict::Mixed(small) => {
                    let t = small.unwrap_or_else(|| Arc::clone(tape));
                    self.confirm_below(&t, leaf, s, level + 1, inside, regs, ch)
                }
            };
            if !ok {
                return false;
            }
        }
        true
    }

    /// The sign the mesher uses at the leaf-grid point `p`: inside
    /// (`true`) or outside, and whether it was certified.
    ///
    /// The point's own interval decides when it can; else any of the
    /// eight leaf-sized cells round it that the octree proved decides
    /// (they can't disagree: one point can't be both inside and outside);
    /// else, with every cell round it a mixed leaf, the point counts as
    /// outside, uncertified. Every cell sharing the point asks this same
    /// function, so the mesh is closed whatever it answers.
    pub fn corner_sign(
        &self,
        tape: &Tape,
        p: [u32; 3],
        regs: &mut Vec<Interval>,
        ch: &mut Vec<Choice>,
    ) -> (bool, bool) {
        let q = [0, 1, 2].map(|a| self.at(a, p[a]));
        if let Some(s) = eval::sign(tape, q, regs, ch) {
            return (s, true);
        }
        for k in 0..8u32 {
            let c = [0, 1, 2].map(|a| i64::from(p[a]) - i64::from((k >> a) & 1));
            if let Some(s) = self.proven(c, regs, ch) {
                return (s, true);
            }
        }
        (false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::Tpms;
    use ryukei::geom::Rigid;

    fn ball(r: f64) -> Node {
        Node::Ball {
            place: Rigid::IDENTITY,
            radius: r,
        }
    }

    #[test]
    fn a_kept_tape_holds_its_box_and_a_box_outside_gets_the_fields() {
        let f = Field::new(&crate::testing::infill_bracket_miniature(), 2.5e-4).unwrap();
        let c = f.classify(&Work::unlimited()).unwrap();
        assert_eq!(c.upper.len(), TAPE_LEVELS as usize);
        let k = c.leaves.len() / 2;
        let b = f.leaf_box(c.leaves[k]);
        let mid = [0, 1, 2].map(|a| (b.min[a] + b.max[a]) / 2.0);
        assert!(Arc::ptr_eq(f.tape_for(&c, mid, mid), &c.tapes[k]));
        let far = [1.0; 3];
        assert!(Arc::ptr_eq(f.tape_for(&c, far, far), f.tape()));
    }

    #[test]
    fn a_face_at_a_whole_number_of_cells_falls_on_no_corner() {
        // A 6 x 4 x 2 mm box at 0.25 mm: each face a whole number of cells
        // from the next.
        let node = Node::Box {
            place: Rigid::IDENTITY,
            size: [6e-3, 4e-3, 2e-3],
        };
        let f = Field::new(&node, 2.5e-4).unwrap();
        let c = f.classify(&Work::unlimited()).unwrap();
        let m = f.mesh(&c, &Work::unlimited()).unwrap();
        assert_eq!(m.uncertain, 0);
        let lo = f.origin();
        let min = node.bounds().unwrap().min;
        for (a, l) in lo.iter().enumerate() {
            let cells = (min[a] - l) / 2.5e-4;
            assert!((cells - cells.round()).abs() > 0.1, "{a}: {cells}");
        }
        assert!((GRID_OFFSET - (2.0 + (3.0 - ryukei::math::sqrt(5.0)) / 2.0)).abs() < 1e-15);
    }

    #[test]
    fn a_field_is_refused_where_it_cannot_be_built() {
        assert!(matches!(
            Field::new(&ball(1.0), 1e-7),
            Err(FieldError::InvalidResolution { .. })
        ));
        assert!(matches!(
            Field::new(&ball(1.0), 1e-6),
            Err(FieldError::TooDeep { .. })
        ));
        let gyroid = Node::Tpms {
            kind: Tpms::Gyroid,
            cell: [0.01; 3],
            phase: [0.0; 3],
        };
        assert!(matches!(
            Field::new(&gyroid, 1e-3),
            Err(FieldError::Unbounded { .. })
        ));
    }

    /// A ball's volume lies within the certified bound, which shrinks as
    /// the resolution does, and full cells never hold an outside sample
    /// nor do leaves lie outside the ball's shell.
    #[test]
    fn a_balls_volume_is_bounded() {
        let r = 0.01;
        let truth = 4.0 / 3.0 * core::f64::consts::PI * r * r * r;
        let mut last = f64::INFINITY;
        for res in [1e-3, 5e-4, 2.5e-4] {
            let f = Field::new(&ball(r), res).unwrap();
            let c = f.classify(&Work::unlimited()).unwrap();
            let v = f.volume(&c);
            assert!(
                (v.value - truth).abs() <= v.bound,
                "{res}: {v:?} against {truth}"
            );
            assert!(v.bound < last);
            last = v.bound;
            let h = 3f64.sqrt() * res;
            for l in &c.leaves {
                let m = [0, 1, 2].map(|a| f.at(a, l[a]) + res / 2.0);
                let d = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt() - r;
                assert!(d.abs() <= h, "leaf {l:?} is {d} from the sphere");
            }
        }
    }

    #[test]
    fn a_budget_refuses_a_whole_level_and_a_cancel_stops() {
        let f = Field::new(&ball(0.01), 5e-4).unwrap();
        let all = f.classify(&Work::unlimited()).unwrap();
        let w = Work::unlimited().with_budget(all.spent - 1);
        match f.classify(&w) {
            Err(FieldError::BudgetExceeded { spent, budget }) => {
                assert!(spent < all.spent && budget == all.spent - 1);
            }
            other => panic!("{other:?}"),
        }
        let w = Work::unlimited().with_budget(all.spent);
        assert_eq!(f.classify(&w).unwrap(), all);
        let flag = std::sync::atomic::AtomicBool::new(true);
        let w = Work::unlimited().with_cancel(&flag);
        assert_eq!(f.classify(&w), Err(FieldError::Cancelled));
    }

    #[test]
    fn one_thread_and_four_classify_alike() {
        let node = Node::Intersect(vec![
            Node::Sheet {
                of: Box::new(Node::Tpms {
                    kind: Tpms::Gyroid,
                    cell: [0.004; 3],
                    phase: [0.0; 3],
                }),
                thickness: 4e-4,
            },
            ball(0.01),
        ]);
        let f = Field::new(&node, 2.5e-4).unwrap();
        let run = |n: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| f.classify(&Work::unlimited()).unwrap())
        };
        assert_eq!(run(1), run(4));
    }

    /// `proven` agrees with the walk: every mixed leaf is `None`, and the
    /// cells next to it are what the walk proved.
    #[test]
    fn proven_agrees_with_the_walk() {
        let f = Field::new(&ball(0.01), 1e-3).unwrap();
        let c = f.classify(&Work::unlimited()).unwrap();
        let (mut r, mut ch) = (Vec::new(), Vec::new());
        let leaves: std::collections::HashSet<[u32; 3]> = c.leaves.iter().copied().collect();
        let n = i64::from(f.cells());
        let mut full = 0u128;
        for x in 0..n {
            for y in 0..n {
                for z in 0..n {
                    let p = f.proven([x, y, z], &mut r, &mut ch);
                    let leaf = leaves.contains(&[x as u32, y as u32, z as u32]);
                    assert_eq!(p.is_none(), leaf, "{x} {y} {z}");
                    if p == Some(true) {
                        full += 1;
                    }
                }
            }
        }
        assert_eq!(full, c.full);
    }
}
