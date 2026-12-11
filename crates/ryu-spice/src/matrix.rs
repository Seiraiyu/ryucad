//! The engine's sparse linear solver (design 1144): LU factorisation with
//! Markowitz ordering and threshold partial pivoting, over real matrices
//! (DC and transient) and complex ones (AC), with no outside numeric
//! crate. Modified nodal analysis gives matrices that are very sparse,
//! neither symmetric nor diagonally dominant, and with structurally zero
//! diagonals on voltage sources' branch rows, so a pivot is chosen by its
//! value, never assumed on the diagonal.
//!
//! The engine finds a circuit's [`Pattern`] once, builds a [`Sparse`] from
//! it, and then for every Newton iteration (or AC frequency point) calls
//! [`Sparse::clear`], adds the devices' stamps and calls
//! [`Sparse::solve`]. The pivot order found by the first solve is reused
//! while it stays numerically sound, so a transient run's thousands of
//! solves do no search.
//!
//! Every floating-point operation happens in an order fixed by the pattern
//! and the pivot order, sequentially, without `mul_add`: the same values
//! give the same bits on every platform and in every build.

use crate::core::C64;
use std::collections::BTreeSet;
use std::fmt::Debug;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// A number the solver works in: `f64` or [`C64`].
pub trait Scalar:
    Copy
    + Default
    + PartialEq
    + Debug
    + Send
    + Sync
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    /// Zero.
    const ZERO: Self;
    /// The size pivoting compares.
    fn magnitude(self) -> f64;
}

impl Scalar for f64 {
    const ZERO: f64 = 0.0;
    fn magnitude(self) -> f64 {
        self.abs()
    }
}

impl Scalar for C64 {
    const ZERO: C64 = C64::ZERO;
    /// `|re| + |im|`, SPICE3's choice for complex pivots: no square root,
    /// and within a factor √2 of the modulus.
    fn magnitude(self) -> f64 {
        self.re.abs() + self.im.abs()
    }
}

/// How small a pivot may be against the largest magnitude in its column
/// of the active submatrix: a candidate `a_ij` passes when
/// `|a_ij| ≥ THRESHOLD · max_k |a_kj|`. SPICE3's default `pivrel`.
pub const THRESHOLD: f64 = 1e-3;

/// Which entries of an n × n matrix may be non-zero; every diagonal is.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    n: usize,
    /// Each row's columns, sorted and without duplicates.
    rows: Vec<Vec<usize>>,
}

impl Pattern {
    /// An n × n pattern holding the diagonal only.
    pub fn new(n: usize) -> Pattern {
        Pattern {
            n,
            rows: (0..n).map(|i| vec![i]).collect(),
        }
    }

    /// Entry `(r, c)` may be non-zero. Inserting an entry twice is the
    /// same as once. An index outside the matrix is a device's bug, and
    /// panics naming it.
    pub fn insert(&mut self, r: usize, c: usize) {
        assert!(
            r < self.n && c < self.n,
            "matrix entry ({r}, {c}) is outside a {n} × {n} matrix",
            n = self.n
        );
        let row = &mut self.rows[r];
        if let Err(at) = row.binary_search(&c) {
            row.insert(at, c);
        }
    }

    /// n.
    pub fn size(&self) -> usize {
        self.n
    }

    /// How many entries the pattern holds, the diagonal included.
    pub fn len(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    /// Whether the matrix is 0 × 0.
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

/// The factors of one factorisation, step by step: step `s` pivots on
/// `order[s] = (p, q)` with value `pivot[s]`, its multipliers are
/// `lower[l_start[s]..l_start[s + 1]]` as `(row, l)`, and its row of U
/// (the pivot's row without the pivot) is `upper[u_start[s]..u_start[s + 1]]`
/// as `(column, u)`, sorted by column.
struct Factors<T> {
    pivot: Vec<T>,
    l_start: Vec<usize>,
    lower: Vec<(usize, T)>,
    u_start: Vec<usize>,
    upper: Vec<(usize, T)>,
}

impl<T: Scalar> Factors<T> {
    fn clear(&mut self) {
        self.pivot.clear();
        self.l_start.clear();
        self.l_start.push(0);
        self.lower.clear();
        self.u_start.clear();
        self.u_start.push(0);
        self.upper.clear();
    }
}

/// The active submatrix during elimination: its rows as sorted
/// `(column, value)` lists (fill-in included) and, for each column, the
/// rows holding an entry in it. Pivoted rows and columns are empty.
/// Kept between solves so their allocations are reused.
struct Active<T> {
    rows: Vec<Vec<(usize, T)>>,
    cols: Vec<Vec<usize>>,
    col_done: Vec<bool>,
    /// Scratch: a row being merged with the pivot's row.
    merged: Vec<(usize, T)>,
    /// Scratch: the rows a step updates.
    hit: Vec<usize>,
    /// Active rows and columns as `(entries, index)`, for the search.
    by_row: BTreeSet<(usize, usize)>,
    by_col: BTreeSet<(usize, usize)>,
    /// A column's largest magnitude, valid while `colmax_at[j]` is the
    /// current step plus one.
    colmax: Vec<f64>,
    colmax_at: Vec<usize>,
}

/// A sparse n × n matrix over a fixed [`Pattern`], and its LU factors.
pub struct Sparse<T> {
    n: usize,
    /// The matrix as compressed rows: row `i`'s entries are
    /// `col[start[i]..start[i + 1]]` (sorted) with values `val[..]`.
    start: Vec<usize>,
    col: Vec<usize>,
    val: Vec<T>,
    /// The pivots as `(row, column)`, in elimination order; empty until a
    /// solve has found them.
    order: Vec<(usize, usize)>,
    orderings: usize,
    factors: Factors<T>,
    active: Active<T>,
    x: Vec<T>,
}

impl<T: Scalar> Sparse<T> {
    /// A matrix of zeros over `p`'s entries.
    pub fn new(p: &Pattern) -> Sparse<T> {
        let n = p.n;
        let mut start = Vec::with_capacity(n + 1);
        start.push(0);
        let mut col = Vec::with_capacity(p.len());
        for row in &p.rows {
            col.extend_from_slice(row);
            start.push(col.len());
        }
        let val = vec![T::ZERO; col.len()];
        Sparse {
            n,
            start,
            col,
            val,
            order: Vec::new(),
            orderings: 0,
            factors: Factors {
                pivot: Vec::with_capacity(n),
                l_start: vec![0],
                lower: Vec::new(),
                u_start: vec![0],
                upper: Vec::new(),
            },
            active: Active {
                rows: vec![Vec::new(); n],
                cols: vec![Vec::new(); n],
                col_done: vec![false; n],
                merged: Vec::new(),
                hit: Vec::new(),
                by_row: BTreeSet::new(),
                by_col: BTreeSet::new(),
                colmax: vec![0.0; n],
                colmax_at: vec![0; n],
            },
            x: vec![T::ZERO; n],
        }
    }

    /// n.
    pub fn size(&self) -> usize {
        self.n
    }

    /// Every value zero again; the pivot order found is kept.
    pub fn clear(&mut self) {
        self.val.fill(T::ZERO);
    }

    /// The position of entry `(r, c)` in `val`, if the pattern holds it.
    fn at(&self, r: usize, c: usize) -> Option<usize> {
        if r >= self.n || c >= self.n {
            return None;
        }
        let (a, b) = (self.start[r], self.start[r + 1]);
        self.col[a..b].binary_search(&c).ok().map(|k| a + k)
    }

    /// `v` added into entry `(r, c)`. An entry outside the pattern is a
    /// device's bug (it stamped what its pattern load didn't insert), and
    /// panics naming it.
    pub fn add(&mut self, r: usize, c: usize, v: T) {
        match self.at(r, c) {
            Some(k) => self.val[k] = self.val[k] + v,
            None => panic!("matrix entry ({r}, {c}) is outside the pattern"),
        }
    }

    /// Entry `(r, c)` as added since the last clear (factoring never
    /// changes it); zero outside the pattern.
    pub fn get(&self, r: usize, c: usize) -> T {
        self.at(r, c).map_or(T::ZERO, |k| self.val[k])
    }

    /// The pivots of the last successful factorisation, as `(row, column)`
    /// in elimination order; empty before one.
    pub fn order(&self) -> &[(usize, usize)] {
        &self.order
    }

    /// How many times a pivot order has been searched for: once at the
    /// first solve, and once more each time a reused order failed.
    pub fn orderings(&self) -> usize {
        self.orderings
    }

    /// `A x = b` solved, `b` becoming `x`.
    ///
    /// The matrix is factored by Gaussian elimination. At each step the
    /// pivot is chosen among the active submatrix's candidates, the
    /// entries `a_ij` that are non-zero and at least [`THRESHOLD`] times
    /// the largest magnitude in their column: the one with the smallest
    /// Markowitz count `(r_i − 1)(c_j − 1)` (`r_i` and `c_j` the entries,
    /// zero or not, in its row and column of the active submatrix), ties
    /// broken by the smaller row index, then the smaller column index. So
    /// the order is a function of the pattern and the values alone. NaN is
    /// never a candidate.
    ///
    /// The order found is reused by later solves as long as each of its
    /// pivots is still a candidate when its step comes; when one is not,
    /// the order is searched for again from the start, the same way.
    ///
    /// The matrix is singular when, at some step, the active submatrix
    /// has no candidate, which happens exactly when every one of its
    /// entries is zero (a column's largest entry always passes the
    /// threshold). The rule is exact, never a guess at a small pivot: a
    /// floating node or a loop of voltage sources gives exact zeros.
    /// Then the answer is `Err(j)`, `j` the smallest column (unknown) not
    /// pivoted, and `b` is left unspecified.
    pub fn solve(&mut self, b: &mut [T]) -> Result<(), usize> {
        assert_eq!(b.len(), self.n, "a right-hand side of the wrong length");
        let reused = !self.order.is_empty() && self.factor(false).is_ok();
        if !reused {
            self.order.clear();
            self.orderings += 1;
            if let Err(j) = self.factor(true) {
                self.order.clear();
                return Err(j);
            }
        }
        self.substitute(b);
        Ok(())
    }

    /// The matrix loaded into the active submatrix and eliminated: by a
    /// search for each pivot (`search`, recording the order), or by the
    /// recorded order, failing with the pivot's column when one is no
    /// longer a candidate.
    fn factor(&mut self, search: bool) -> Result<(), usize> {
        self.load(search);
        for step in 0..self.n {
            let (p, q) = if search {
                match self.active.pick(step) {
                    Some(pq) => pq,
                    None => {
                        let j = (0..self.n).find(|&j| !self.active.col_done[j]);
                        return Err(j.unwrap_or(0));
                    }
                }
            } else {
                let (p, q) = self.order[step];
                if !self.active.candidate(p, q, step) {
                    return Err(q);
                }
                (p, q)
            };
            if search {
                self.order.push((p, q));
            }
            self.active.eliminate(p, q, search, &mut self.factors);
        }
        Ok(())
    }

    /// The matrix's values copied into the active submatrix, the factors
    /// emptied, and (for a search) the rows and columns by their counts.
    fn load(&mut self, search: bool) {
        let a = &mut self.active;
        for j in 0..self.n {
            a.cols[j].clear();
            a.col_done[j] = false;
            a.colmax_at[j] = 0;
        }
        for i in 0..self.n {
            let row = &mut a.rows[i];
            row.clear();
            for k in self.start[i]..self.start[i + 1] {
                row.push((self.col[k], self.val[k]));
                a.cols[self.col[k]].push(i);
            }
        }
        a.by_row.clear();
        a.by_col.clear();
        if search {
            for i in 0..self.n {
                a.by_row.insert((a.rows[i].len(), i));
                a.by_col.insert((a.cols[i].len(), i));
            }
        }
        self.factors.clear();
    }

    /// Forward and back substitution through the factors, in step order.
    fn substitute(&mut self, b: &mut [T]) {
        let f = &self.factors;
        for (s, &(p, _)) in self.order.iter().enumerate() {
            let bp = b[p];
            for &(i, l) in &f.lower[f.l_start[s]..f.l_start[s + 1]] {
                b[i] = b[i] - l * bp;
            }
        }
        for (s, &(p, q)) in self.order.iter().enumerate().rev() {
            let mut sum = b[p];
            for &(j, u) in &f.upper[f.u_start[s]..f.u_start[s + 1]] {
                sum = sum - u * self.x[j];
            }
            self.x[q] = sum / f.pivot[s];
        }
        b.copy_from_slice(&self.x);
    }
}

impl<T: Scalar> Active<T> {
    /// The value of active entry `(i, j)`, if row `i` holds it.
    fn value(&self, i: usize, j: usize) -> Option<T> {
        let row = &self.rows[i];
        row.binary_search_by_key(&j, |e| e.0).ok().map(|k| row[k].1)
    }

    /// The largest magnitude in column `j` of the active submatrix,
    /// computed once per step. NaN is skipped.
    fn colmax(&mut self, j: usize, step: usize) -> f64 {
        if self.colmax_at[j] != step + 1 {
            let mut max = 0.0f64;
            for &i in &self.cols[j] {
                let row = &self.rows[i];
                if let Ok(k) = row.binary_search_by_key(&j, |e| e.0) {
                    let m = row[k].1.magnitude();
                    if m > max {
                        max = m;
                    }
                }
            }
            self.colmax[j] = max;
            self.colmax_at[j] = step + 1;
        }
        self.colmax[j]
    }

    /// Whether `v` in column `j` may be a pivot: non-zero, not NaN, and at
    /// least [`THRESHOLD`] times its column's largest magnitude.
    fn passes(&mut self, v: T, j: usize, step: usize) -> bool {
        let m = v.magnitude();
        m > 0.0 && m >= THRESHOLD * self.colmax(j, step)
    }

    /// Whether active entry `(i, j)` may be a pivot.
    fn candidate(&mut self, i: usize, j: usize, step: usize) -> bool {
        match self.value(i, j) {
            Some(v) => self.passes(v, j, step),
            None => false,
        }
    }

    /// The candidate with the smallest key `(Markowitz count, row,
    /// column)`, or `None` when there is none.
    ///
    /// Rows and columns are visited by increasing count `k` (Duff, Erisman
    /// and Reid, *Direct Methods for Sparse Matrices*, §9.2): once every
    /// row and column with fewer than `k` entries has been seen, every
    /// unseen entry has a count of at least `(k − 1)²`, so the search
    /// stops when the best found is below that. Equal counts are searched
    /// on, so the tie rule is decided over every tied candidate.
    fn pick(&mut self, step: usize) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize, usize)> = None;
        let mut k = 0;
        loop {
            let next_row = self.by_row.range((k, 0)..).next().map(|e| e.0);
            let next_col = self.by_col.range((k, 0)..).next().map(|e| e.0);
            k = match (next_row, next_col) {
                (Some(r), Some(c)) => r.min(c),
                (Some(r), None) => r,
                (None, Some(c)) => c,
                (None, None) => break,
            };
            let floor = k.saturating_sub(1).saturating_mul(k.saturating_sub(1));
            if best.is_some_and(|b| b.0 < floor) {
                break;
            }
            let rows: Vec<usize> = self.by_row.range((k, 0)..(k + 1, 0)).map(|e| e.1).collect();
            for i in rows {
                for e in 0..self.rows[i].len() {
                    let (j, v) = self.rows[i][e];
                    self.consider(i, j, v, step, &mut best);
                }
            }
            let cols: Vec<usize> = self.by_col.range((k, 0)..(k + 1, 0)).map(|e| e.1).collect();
            for j in cols {
                for e in 0..self.cols[j].len() {
                    let i = self.cols[j][e];
                    if let Some(v) = self.value(i, j) {
                        self.consider(i, j, v, step, &mut best);
                    }
                }
            }
            k += 1;
        }
        best.map(|b| (b.1, b.2))
    }

    /// `best` replaced by entry `(i, j)` when it is a candidate with a
    /// smaller key.
    fn consider(
        &mut self,
        i: usize,
        j: usize,
        v: T,
        step: usize,
        best: &mut Option<(usize, usize, usize)>,
    ) {
        let count = (self.rows[i].len() - 1).saturating_mul(self.cols[j].len() - 1);
        let key = (count, i, j);
        if best.is_some_and(|b| b <= key) {
            return;
        }
        if self.passes(v, j, step) {
            *best = Some(key);
        }
    }

    /// One elimination step on pivot `(p, q)`: row `p` becomes a row of U,
    /// column `q`'s other entries become multipliers of L, and every row
    /// with an entry in column `q` (in increasing row order) has `l` times
    /// the pivot's row subtracted, creating fill-in where the pivot's row
    /// has an entry it lacks. Every structural entry is updated, zero or
    /// not, so the structure depends on the order alone.
    fn eliminate(&mut self, p: usize, q: usize, search: bool, f: &mut Factors<T>) {
        let mut urow = std::mem::take(&mut self.rows[p]);
        if search {
            self.by_row.remove(&(urow.len(), p));
            self.by_col.remove(&(self.cols[q].len(), q));
        }
        let at = urow
            .binary_search_by_key(&q, |e| e.0)
            .expect("the pivot is in its row");
        let v = urow.remove(at).1;
        f.pivot.push(v);
        f.upper.extend_from_slice(&urow);
        f.u_start.push(f.upper.len());
        self.col_done[q] = true;
        for &(j, _) in &urow {
            if search {
                self.by_col.remove(&(self.cols[j].len(), j));
            }
            let c = &mut self.cols[j];
            let at = c
                .iter()
                .position(|&r| r == p)
                .expect("the row is in its columns");
            c.swap_remove(at);
        }
        let mut hit = std::mem::take(&mut self.hit);
        hit.clear();
        hit.extend(self.cols[q].iter().copied().filter(|&i| i != p));
        hit.sort_unstable();
        self.cols[q].clear();
        for &i in &hit {
            if search {
                self.by_row.remove(&(self.rows[i].len(), i));
            }
            let row = &mut self.rows[i];
            let at = row
                .binary_search_by_key(&q, |e| e.0)
                .expect("the row is in the pivot's column");
            let l = row.remove(at).1 / v;
            f.lower.push((i, l));
            let merged = &mut self.merged;
            merged.clear();
            let (mut a, mut b) = (0, 0);
            while a < row.len() || b < urow.len() {
                let ja = row.get(a).map_or(usize::MAX, |e| e.0);
                let jb = urow.get(b).map_or(usize::MAX, |e| e.0);
                if ja < jb {
                    merged.push(row[a]);
                    a += 1;
                } else if jb < ja {
                    merged.push((jb, -(l * urow[b].1)));
                    self.cols[jb].push(i);
                    b += 1;
                } else {
                    merged.push((ja, row[a].1 - l * urow[b].1));
                    a += 1;
                    b += 1;
                }
            }
            std::mem::swap(row, merged);
            if search {
                self.by_row.insert((self.rows[i].len(), i));
            }
        }
        f.l_start.push(f.lower.len());
        if search {
            for &(j, _) in &urow {
                self.by_col.insert((self.cols[j].len(), j));
            }
        }
        urow.clear();
        self.rows[p] = urow;
        self.hit = hit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(a: &[&[f64]]) -> Sparse<f64> {
        let n = a.len();
        let mut p = Pattern::new(n);
        for (i, row) in a.iter().enumerate() {
            for (j, &v) in row.iter().enumerate() {
                if v != 0.0 {
                    p.insert(i, j);
                }
            }
        }
        let mut m = Sparse::new(&p);
        fill(&mut m, a);
        m
    }

    fn fill(m: &mut Sparse<f64>, a: &[&[f64]]) {
        m.clear();
        for (i, row) in a.iter().enumerate() {
            for (j, &v) in row.iter().enumerate() {
                if v != 0.0 {
                    m.add(i, j, v);
                }
            }
        }
    }

    /// Within a few ulps of `want`: these systems are well conditioned.
    fn close(got: &[f64], want: &[f64]) {
        for (g, w) in got.iter().zip(want) {
            assert!(
                (g - w).abs() <= 1e-12 * w.abs().max(1.0),
                "{got:?} != {want:?}"
            );
        }
    }

    #[test]
    fn a_pattern_holds_its_diagonal_and_ignores_duplicates() {
        let mut p = Pattern::new(3);
        assert_eq!(p.len(), 3);
        p.insert(0, 2);
        p.insert(0, 2);
        p.insert(2, 0);
        assert_eq!(p.len(), 5);
        assert_eq!(p.size(), 3);
    }

    #[test]
    #[should_panic(expected = "matrix entry (3, 0)")]
    fn a_pattern_refuses_an_entry_outside_the_matrix() {
        Pattern::new(3).insert(3, 0);
    }

    #[test]
    fn add_accumulates_and_clear_zeroes() {
        let mut p = Pattern::new(2);
        p.insert(0, 1);
        let mut m = Sparse::<f64>::new(&p);
        m.add(0, 1, 2.0);
        m.add(0, 1, 0.5);
        assert_eq!(m.get(0, 1), 2.5);
        assert_eq!(m.get(1, 0), 0.0);
        m.clear();
        assert_eq!(m.get(0, 1), 0.0);
    }

    #[test]
    #[should_panic(expected = "matrix entry (1, 0) is outside the pattern")]
    fn add_outside_the_pattern_panics() {
        let mut m = Sparse::<f64>::new(&Pattern::new(2));
        m.add(1, 0, 1.0);
    }

    #[test]
    fn a_zero_diagonal_is_pivoted_off_the_diagonal() {
        let mut m = matrix(&[&[0.0, 2.0], &[4.0, 0.0]]);
        let mut b = [6.0, 8.0];
        m.solve(&mut b).unwrap();
        assert_eq!(b, [2.0, 3.0]);
    }

    #[test]
    fn a_voltage_source_and_two_resistors_divide() {
        // Unknowns v1, v2 and the source's current; 5 V on node 1, 1 kΩ
        // from 1 to 2 and from 2 to ground. The branch row has a zero
        // diagonal (MNA, Vladimirescu's *The SPICE Book*, §2.4).
        let g = 1e-3;
        let mut m = matrix(&[&[g, -g, 1.0], &[-g, 2.0 * g, 0.0], &[1.0, 0.0, 0.0]]);
        let mut b = [0.0, 0.0, 5.0];
        m.solve(&mut b).unwrap();
        close(&b, &[5.0, 2.5, -2.5e-3]);
    }

    #[test]
    fn ties_go_to_the_smaller_row_then_column() {
        // Every entry has Markowitz count 0 here; (0, 1) has the smallest
        // row, and of row 0's entries the smallest column.
        let mut m = matrix(&[&[0.0, 1.0], &[1.0, 0.0]]);
        m.solve(&mut [1.0, 1.0]).unwrap();
        assert_eq!(m.order(), &[(0, 1), (1, 0)]);
        // All four entries count 1: (0, 0) first.
        let mut m = matrix(&[&[2.0, 1.0], &[1.0, 2.0]]);
        m.solve(&mut [1.0, 1.0]).unwrap();
        assert_eq!(m.order(), &[(0, 0), (1, 1)]);
    }

    #[test]
    fn the_smallest_markowitz_count_wins_over_the_index() {
        // Row 2 is a singleton: (2, 2) counts 0 against 2 or more.
        let mut m = matrix(&[&[4.0, 1.0, 1.0], &[1.0, 4.0, 1.0], &[0.0, 0.0, 5.0]]);
        m.solve(&mut [1.0, 1.0, 1.0]).unwrap();
        assert_eq!(m.order()[0], (2, 2));
    }

    #[test]
    fn a_pivot_below_the_threshold_is_passed_over() {
        // (0, 0) would win the tie but is 1e-4 against 1 in its column.
        let mut m = matrix(&[&[1e-4, 1.0], &[1.0, 1.0]]);
        let mut b = [1.0, 2.0];
        m.solve(&mut b).unwrap();
        assert_eq!(m.order()[0], (0, 1));
        let x0 = 1.0 / (1.0 - 1e-4);
        close(&b, &[x0, 1.0 - 1e-4 * x0]);
    }

    #[test]
    fn a_reused_order_gives_what_a_fresh_one_does() {
        let a: &[&[f64]] = &[&[2.0, 1.0, 0.0], &[1.0, 3.0, 1.0], &[0.0, 1.0, 4.0]];
        let a2: &[&[f64]] = &[&[5.0, -1.0, 0.0], &[2.0, 3.0, 0.5], &[0.0, 1.5, 4.0]];
        let mut m = matrix(a);
        m.solve(&mut [1.0, 2.0, 3.0]).unwrap();
        fill(&mut m, a2);
        let mut b = [1.0, 2.0, 3.0];
        m.solve(&mut b).unwrap();
        assert_eq!(m.orderings(), 1);
        let mut fresh = matrix(a2);
        let mut c = [1.0, 2.0, 3.0];
        fresh.solve(&mut c).unwrap();
        assert_eq!(m.order(), fresh.order());
        assert_eq!(b.map(f64::to_bits), c.map(f64::to_bits));
    }

    #[test]
    fn a_reused_pivot_that_fails_the_threshold_is_searched_again() {
        let mut m = matrix(&[&[2.0, 1.0], &[1.0, 2.0]]);
        m.solve(&mut [1.0, 1.0]).unwrap();
        assert_eq!(m.order()[0], (0, 0));
        fill(&mut m, &[&[1e-5, 1.0], &[1.0, 1.0]]);
        let mut b = [1.0, 2.0];
        m.solve(&mut b).unwrap();
        assert_eq!(m.orderings(), 2);
        assert_eq!(m.order()[0], (0, 1));
        let x0 = 1.0 / (1.0 - 1e-5);
        close(&b, &[x0, 1.0 - 1e-5 * x0]);
    }

    #[test]
    fn a_complex_system_solves_to_its_hand_values() {
        // A = [[2, j, 0], [j, 3, 1], [0, 1, 1 + j]] and x = [1, j, 1]
        // give b = [2 + j·j, j + 3j + 1, j + 1 + j] = [1, 1 + 4j, 1 + 2j].
        let mut p = Pattern::new(3);
        for (r, c) in [(0, 1), (1, 0), (1, 2), (2, 1)] {
            p.insert(r, c);
        }
        let mut m = Sparse::<C64>::new(&p);
        m.add(0, 0, C64::real(2.0));
        m.add(0, 1, C64::imag(1.0));
        m.add(1, 0, C64::imag(1.0));
        m.add(1, 1, C64::real(3.0));
        m.add(1, 2, C64::real(1.0));
        m.add(2, 1, C64::real(1.0));
        m.add(2, 2, C64::new(1.0, 1.0));
        let mut b = [C64::real(1.0), C64::new(1.0, 4.0), C64::new(1.0, 2.0)];
        m.solve(&mut b).unwrap();
        let want = [C64::real(1.0), C64::imag(1.0), C64::real(1.0)];
        for (g, w) in b.iter().zip(want) {
            assert!((*g - w).abs() <= 1e-14, "{b:?}");
        }
    }

    #[test]
    fn a_floating_node_is_singular_at_its_unknown() {
        // Node 1 touches nothing: its row and column are zero.
        let mut p = Pattern::new(3);
        p.insert(0, 2);
        p.insert(2, 0);
        let mut m = Sparse::<f64>::new(&p);
        m.add(0, 0, 1.0);
        m.add(0, 2, 1.0);
        m.add(2, 0, 1.0);
        assert_eq!(m.solve(&mut [0.0, 0.0, 1.0]), Err(1));
        assert!(m.order().is_empty());
    }

    #[test]
    fn a_loop_of_voltage_sources_is_singular_at_the_second_source() {
        // Node 1 with 1 Ω to ground, and two sources from node 1 to
        // ground: unknowns v1, i1, i2. Their rows are equal, so the
        // second's elimination leaves an exact zero.
        let mut m = matrix(&[&[1.0, 1.0, 1.0], &[1.0, 0.0, 0.0], &[1.0, 0.0, 0.0]]);
        assert_eq!(m.solve(&mut [0.0, 1.0, 2.0]), Err(2));
    }

    #[test]
    fn an_empty_matrix_solves() {
        let mut m = Sparse::<f64>::new(&Pattern::new(0));
        assert_eq!(m.solve(&mut []), Ok(()));
    }

    /// A tridiagonal n × n: 2 on the diagonal, -1 beside it, so its
    /// solution for `b = A·1` is all ones.
    fn ladder(n: usize) -> (Sparse<f64>, Vec<f64>) {
        let mut p = Pattern::new(n);
        for i in 1..n {
            p.insert(i, i - 1);
            p.insert(i - 1, i);
        }
        let mut m = Sparse::new(&p);
        let mut b = vec![0.0; n];
        for (i, bi) in b.iter_mut().enumerate() {
            m.add(i, i, 2.0);
            *bi += 2.0;
            if i > 0 {
                m.add(i, i - 1, -1.0);
                *bi -= 1.0;
            }
            if i + 1 < n {
                m.add(i, i + 1, -1.0);
                *bi -= 1.0;
            }
        }
        (m, b)
    }

    #[test]
    fn a_ten_thousand_unknown_ladder_solves_without_fill() {
        let (mut m, b0) = ladder(10_000);
        let mut b = b0.clone();
        m.solve(&mut b).unwrap();
        // Roundoff grows with n on this system; 1e-6 is far above it.
        assert!(b.iter().all(|x| (x - 1.0).abs() < 1e-6));
        assert!(m.factors.upper.len() + m.factors.lower.len() <= 2 * 10_000);
        for _ in 0..3 {
            let mut b = b0.clone();
            m.solve(&mut b).unwrap();
        }
        assert_eq!(m.orderings(), 1);
    }
}
