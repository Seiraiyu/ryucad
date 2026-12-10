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

    /// `A x = b` solved, `b` becoming `x` (Task 3).
    pub fn solve(&mut self, _b: &mut [T]) -> Result<(), usize> {
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
