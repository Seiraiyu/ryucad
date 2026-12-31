//! An under-determined piece read by its hubs: the variables many
//! equations share (a plate with hundreds of screws on it), without which
//! it falls apart into small blocks that reach each other only through
//! them.
//!
//! Order the piece's variables block by block with the hubs last and its
//! Jacobian is block diagonal but for the hubs' columns. Each block is
//! triangularized alone by its own rows (`Qᵀ J_i P = [R_i S_i]`); rows it
//! has past its variables say something about the hubs alone, and are
//! triangularized together after them. The null space follows by back
//! substitution, block by block, so the cost grows with the blocks'
//! number and not with its cube.
//!
//! The dense reading ([`super::diagnose`]) counts a pivoted QR's diagonal
//! entries against a tolerance. The two could disagree only about a
//! matrix that is nearly rank deficient, so [`read`] answers only when
//! the piece is certainly far from that: it bounds the smallest singular
//! value of the whole piece from below, from the inverses of the blocks'
//! triangles, and in a column-pivoted QR of `n` columns no diagonal entry
//! is smaller than that over `√n` (the entry is the largest column norm
//! left, and what is left has at least that norm). Anything else is
//! `None`, and the caller reads the piece as it always has.

use super::linalg::Mat;
use ryukei::math;

/// How many times over the bound must clear what the dense reading's rank
/// needs.
pub const MARGIN: f64 = 100.0;

/// One block: its rows and its variables, by index into the piece.
#[derive(Default)]
struct Block {
    rows: Vec<usize>,
    vars: Vec<usize>,
}

/// A block's rows (or the hubs') triangularized: `R`, row by row, over
/// its columns in `perm`'s order and then the `extra` ones.
struct Triangle {
    a: Mat,
    perm: Vec<usize>,
    rank: usize,
}

fn norm2(v: impl Iterator<Item = f64>) -> f64 {
    v.map(|x| x * x).fold(0.0, |s, x| s + x)
}

/// Householder QR with column pivoting over the first `n` columns of `a`,
/// carrying the rest along; `rank` is how many diagonal entries are not
/// zero.
fn triangle(mut a: Mat, n: usize) -> Triangle {
    let (m, all) = (a.rows, a.cols);
    let mut perm: Vec<usize> = (0..n).collect();
    let mut rank = 0;
    for k in 0..m.min(n) {
        let size = |a: &Mat, j: usize| norm2((k..m).map(|i| a.at(i, j)));
        let (mut best, mut best_norm) = (k, size(&a, k));
        for j in k + 1..n {
            let c = size(&a, j);
            if c > best_norm {
                best = j;
                best_norm = c;
            }
        }
        if best_norm == 0.0 {
            break;
        }
        if best != k {
            for i in 0..m {
                a.data.swap(i * all + k, i * all + best);
            }
            perm.swap(k, best);
        }
        rank += 1;
        let alpha = math::sqrt(best_norm);
        let s = if a.at(k, k) >= 0.0 { -alpha } else { alpha };
        let mut v: Vec<f64> = (k..m).map(|i| a.at(i, k)).collect();
        v[0] -= s;
        let vv = norm2(v.iter().copied());
        for j in k + 1..all {
            let d = v
                .iter()
                .enumerate()
                .fold(0.0, |d, (i, x)| d + x * a.at(k + i, j));
            let f = 2.0 * d / vv;
            for (i, x) in v.iter().enumerate() {
                *a.at_mut(k + i, j) -= f * x;
            }
        }
        *a.at_mut(k, k) = s;
        for i in k + 1..m {
            *a.at_mut(i, k) = 0.0;
        }
    }
    Triangle { a, perm, rank }
}

impl Triangle {
    /// Solves `R₁₁ z = b` over the first `rank` columns.
    fn back(&self, b: &mut [f64]) {
        for i in (0..self.rank).rev() {
            let s = (i + 1..self.rank).fold(b[i], |s, k| s - self.a.at(i, k) * b[k]);
            b[i] = s / self.a.at(i, i);
        }
    }

    /// The Frobenius norm of `R₁₁⁻¹`: one over it is at most the smallest
    /// singular value of the rows triangularized.
    fn inverse_norm(&self) -> f64 {
        let r = self.rank;
        let mut sum = 0.0;
        for j in 0..r {
            let mut e = vec![0.0; r];
            e[j] = 1.0;
            self.back(&mut e);
            sum += norm2(e.into_iter());
        }
        math::sqrt(sum)
    }
}

/// The blocks left of a piece without its hubs, ordered by their first
/// variable, and the rows that read only hubs.
fn split(
    rows: &[Vec<(usize, f64)>],
    vars: usize,
    hub: &[Option<usize>],
) -> (Vec<Block>, Vec<usize>) {
    let mut parent: Vec<usize> = (0..vars).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut first = vec![None; rows.len()];
    for (r, row) in rows.iter().enumerate() {
        for &(v, _) in row {
            if hub[v].is_some() {
                continue;
            }
            match first[r] {
                None => first[r] = Some(v),
                Some(f) => {
                    let (a, b) = (find(&mut parent, f), find(&mut parent, v));
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    // A root is its block's first variable.
    let mut at = vec![usize::MAX; vars];
    let mut blocks: Vec<Block> = Vec::new();
    for v in (0..vars).filter(|&v| hub[v].is_none()) {
        let r = find(&mut parent, v);
        if r == v {
            at[v] = blocks.len();
            blocks.push(Block::default());
        }
        blocks[at[r]].vars.push(v);
    }
    let mut alone = Vec::new();
    for (r, f) in first.into_iter().enumerate() {
        match f {
            Some(f) => blocks[at[find(&mut parent, f)]].rows.push(r),
            None => alone.push(r),
        }
    }
    (blocks, alone)
}

/// A basis of the null space of a piece of full row rank, each vector a
/// unit one over its `vars` variables: `rows` are its equations' partial
/// derivatives by variable, `hubs` the variables to read it by
/// (ascending), and `floor` what the dense reading takes for zero. `None`
/// when the piece isn't certain to have full row rank by that reading; else with the bound below its smallest singular
/// value that made it certain.
pub fn read(
    rows: &[Vec<(usize, f64)>],
    vars: usize,
    hubs: &[usize],
    floor: f64,
) -> Option<(Vec<Vec<f64>>, f64)> {
    let nh = hubs.len();
    let mut hub = vec![None; vars];
    for (h, &v) in hubs.iter().enumerate() {
        hub[v] = Some(h);
    }
    let (blocks, alone) = split(rows, vars, &hub);
    // What every row says of the hubs once its block's variables are out.
    let mut left: Vec<f64> = Vec::new();
    let hubs_of = |r: usize, out: &mut [f64]| {
        for &(v, g) in &rows[r] {
            if let Some(h) = hub[v] {
                out[h] += g;
            }
        }
    };
    for &r in &alone {
        let at = left.len();
        left.resize(at + nh, 0.0);
        hubs_of(r, &mut left[at..]);
    }
    let mut done: Vec<Triangle> = Vec::with_capacity(blocks.len());
    let (mut inverse, mut coupling) = (0.0f64, 0.0);
    for b in &blocks {
        let n = b.vars.len();
        let mut a = Mat::zeros(b.rows.len(), n + nh);
        for (i, &r) in b.rows.iter().enumerate() {
            let row = &mut a.data[i * (n + nh)..(i + 1) * (n + nh)];
            for &(v, g) in &rows[r] {
                if hub[v].is_none() {
                    row[b.vars.binary_search(&v).expect("a row's own block")] += g;
                }
            }
            hubs_of(r, &mut row[n..]);
        }
        let t = triangle(a, n);
        if t.rank < b.rows.len().min(n) {
            if std::env::var_os("SHOW").is_some() {
                eprintln!("HUBR 0 block");
            } // TEMP
            return None;
        }
        inverse = inverse.max(t.inverse_norm());
        for i in 0..t.rank {
            coupling += norm2(t.a.row(i)[n..].iter().copied());
        }
        for i in t.rank..b.rows.len() {
            left.extend_from_slice(&t.a.row(i)[n..]);
        }
        done.push(t);
    }
    let nl = left.len().checked_div(nh).unwrap_or(0);
    if (nh == 0 && !alone.is_empty()) || nl > nh {
        return None;
    }
    let top = triangle(
        Mat {
            rows: nl,
            cols: nh,
            data: left,
        },
        nh,
    );
    if top.rank < nl {
        if std::env::var_os("SHOW").is_some() {
            eprintln!("HUBR 0 top");
        } // TEMP
        return None;
    }
    // The whole piece's smallest singular value is at least
    // `a b / (a + b + c)` for the blocks' `a`, the hubs' `b` and the
    // coupling `c` between them; here by their inverses.
    let above = top.inverse_norm();
    let whole = inverse + above + inverse * above * math::sqrt(coupling);
    let short = whole * MARGIN * floor * math::sqrt(vars as f64);
    if std::env::var_os("SHOW").is_some() {
        eprintln!("HUBR {:e} eqs {} vars {}", MARGIN / short, rows.len(), vars);
    } // TEMP
    if short.is_nan() || short >= 1.0 {
        return None;
    }
    let mut out = Vec::new();
    let mut unit = |x: Vec<f64>| {
        let n = math::sqrt(norm2(x.iter().copied()));
        out.push(x.into_iter().map(|v| v / n).collect());
    };
    // The hubs' motions, and every block's as it follows them.
    for free in top.rank..nh {
        let mut z: Vec<f64> = (0..top.rank).map(|i| -top.a.at(i, free)).collect();
        top.back(&mut z);
        let mut s = vec![0.0; nh];
        for (k, &v) in z.iter().enumerate() {
            s[top.perm[k]] = v;
        }
        s[top.perm[free]] = 1.0;
        let mut x = vec![0.0; vars];
        for (h, &v) in hubs.iter().enumerate() {
            x[v] = s[h];
        }
        for (b, t) in blocks.iter().zip(&done) {
            let n = b.vars.len();
            let mut z: Vec<f64> = (0..t.rank)
                .map(|i| -(0..nh).fold(0.0, |d, h| d + t.a.at(i, n + h) * s[h]))
                .collect();
            t.back(&mut z);
            for (k, &v) in z.iter().enumerate() {
                x[b.vars[t.perm[k]]] = v;
            }
        }
        unit(x);
    }
    // Each block's own, the hubs still.
    for (b, t) in blocks.iter().zip(&done) {
        for free in t.rank..b.vars.len() {
            let mut z: Vec<f64> = (0..t.rank).map(|i| -t.a.at(i, free)).collect();
            t.back(&mut z);
            let mut x = vec![0.0; vars];
            for (k, &v) in z.iter().enumerate() {
                x[b.vars[t.perm[k]]] = v;
            }
            x[b.vars[t.perm[free]]] = 1.0;
            unit(x);
        }
    }
    Some((out, 1.0 / whole))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryukei_testkit::Lcg;

    /// `k` blocks of three variables with two rows each, and one row on
    /// the two hubs (variables 0 and 1) alone.
    fn arrow(g: &mut Lcg, k: usize) -> Vec<Vec<(usize, f64)>> {
        let mut rows = vec![vec![(0, 1.0), (1, g.next_f64(-1.0, 1.0))]];
        for b in 0..k {
            for r in 0..2 {
                let mut row: Vec<_> = (0..2).map(|h| (h, g.next_f64(-1.0, 1.0))).collect();
                for v in 0..3 {
                    let near = if v == r { 2.0 } else { 0.0 };
                    row.push((2 + 3 * b + v, near + g.next_f64(-0.5, 0.5)));
                }
                rows.push(row);
            }
        }
        rows
    }

    #[test]
    fn null_vectors_are_every_way_to_move() {
        let mut g = Lcg::new(1);
        for k in 1..20 {
            let (rows, vars) = (arrow(&mut g, k), 2 + 3 * k);
            let (null, floor) = read(&rows, vars, &[0, 1], 1e-8).unwrap();
            assert_eq!(null.len(), vars - rows.len());
            assert!(floor > 0.0);
            for x in &null {
                assert!((norm2(x.iter().copied()) - 1.0).abs() < 1e-14);
                for row in &rows {
                    let d: f64 = row.iter().map(|&(v, c)| c * x[v]).sum();
                    assert!(d.abs() < 1e-14, "{d}");
                }
            }
            let independent = Mat {
                rows: null.len(),
                cols: vars,
                data: null.concat(),
            };
            assert_eq!(crate::core::linalg::qr(&independent, 1e-8).rank, vars - rows.len());
        }
    }

    #[test]
    fn rows_that_nearly_repeat_are_left_to_the_dense_reading() {
        let mut g = Lcg::new(2);
        let rows = arrow(&mut g, 8);
        for r in [0, 5] {
            for by in [0.0, 1e-12, 1e-9, 1e-7] {
                let mut twice = rows.clone();
                let mut again = rows[r].clone();
                again[1].1 += by;
                twice.push(again);
                assert_eq!(read(&twice, 26, &[0, 1], 1e-8), None, "{r} {by}");
            }
        }
    }
}
