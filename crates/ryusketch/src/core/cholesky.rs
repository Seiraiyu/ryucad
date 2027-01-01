//! Cholesky for the solver's steps, in panels (#2729).
//!
//! Every entry of the factor is its entry of the matrix less the products
//! of the columns before it, taken off one at a time in column order, as
//! the textbook's three loops do. Only which entry is worked on when
//! differs: a panel of columns at a time, so that what is read stays in
//! the cache, several entries go side by side, and rows go to threads.
//! Every entry goes through the same operations in the same order, and no
//! entry's are split, so the bits are the textbook's whatever the panel's
//! width or the number of threads. Nothing is fused.

// Index loops read like the textbook algorithms they are.
#![allow(clippy::needless_range_loop)]

use super::linalg::Mat;
use rayon::prelude::*;
use ryukei::math;

/// How many columns a panel has.
const PANEL: usize = 64;
/// How many rows of a panel are held side by side.
const WIDE: usize = 8;
/// How many rows the panel is taken off at once.
const TALL: usize = 4;
/// The fewest rows under a panel worth sharing among threads.
const SHARED: usize = 512;

/// One column of a panel over [`WIDE`] rows.
type Lane = [f64; WIDE];

/// Solves `a x = b` for symmetric positive definite `a`, of which only the
/// lower half is read; `None` if a pivot isn't positive.
pub fn cholesky_solve(a: Mat, b: &[f64]) -> Option<Vec<f64>> {
    let n = a.rows;
    let mut l = a;
    if !factor(&mut l.data, n) {
        return None;
    }
    let mut y = vec![0.0; n];
    for i in 0..n {
        let (row, mut s) = (l.row(i), b[i]);
        for k in 0..i {
            s -= row[k] * y[k];
        }
        y[i] = s / row[i];
    }
    // The factor's columns as rows, to be read along.
    mirror(&mut l.data, n);
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let (row, mut s) = (l.row(i), y[i]);
        for k in i + 1..n {
            s -= row[k] * x[k];
        }
        x[i] = s / row[i];
    }
    Some(x)
}

/// Writes the lower half of the `n × n` matrix `a` over its upper half, a
/// small square at a time.
pub(super) fn mirror(a: &mut [f64], n: usize) {
    const SIDE: usize = 32;
    for rows in (0..n).step_by(SIDE) {
        for cols in (0..=rows).step_by(SIDE) {
            for i in rows..(rows + SIDE).min(n) {
                for j in cols..(cols + SIDE).min(i) {
                    a[j * n + i] = a[i * n + j];
                }
            }
        }
    }
}

/// Factors the `n × n` matrix `a` in its lower half, leaving anything in
/// its upper; whether every pivot was positive.
fn factor(a: &mut [f64], n: usize) -> bool {
    let mut pack: Vec<Lane> = Vec::new();
    for from in (0..n).step_by(PANEL) {
        let to = (from + PANEL).min(n);
        let (top, under) = a.split_at_mut(to * n);
        if !corner(top, n, from, to) {
            return false;
        }
        if under.is_empty() {
            break;
        }
        let corner: Vec<&[f64]> = (from..to).map(|i| &top[i * n + from..i * n + to]).collect();
        let w = to - from;
        let rows = n - to;
        pack.clear();
        pack.resize(rows.div_ceil(WIDE) * w, [0.0; WIDE]);
        if rows < SHARED {
            for (rows, lanes) in under.chunks_mut(WIDE * n).zip(pack.chunks_mut(w)) {
                finish(rows, lanes, n, from, &corner);
            }
            for (i, rows) in under.chunks_mut(TALL * n).enumerate() {
                take_off(rows, &pack, n, from, to, i * TALL);
            }
        } else {
            (under.par_chunks_mut(WIDE * n).zip(pack.par_chunks_mut(w)))
                .for_each(|(rows, lanes)| finish(rows, lanes, n, from, &corner));
            (under.par_chunks_mut(TALL * n).enumerate())
                .for_each(|(i, rows)| take_off(rows, &pack, n, from, to, i * TALL));
        }
    }
    true
}

/// Factors the panel's own rows; whether every pivot was positive.
fn corner(a: &mut [f64], n: usize, from: usize, to: usize) -> bool {
    for i in from..to {
        for j in from..=i {
            let mut s = a[i * n + j];
            for k in from..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            if i == j {
                if s.is_nan() || s <= 0.0 {
                    return false;
                }
                a[i * n + i] = math::sqrt(s);
            } else {
                a[i * n + j] = s / a[j * n + j];
            }
        }
    }
    true
}

/// Finishes the panel's columns of up to [`WIDE`] rows under it, leaving
/// them in `lanes` too, side by side.
fn finish(rows: &mut [f64], lanes: &mut [Lane], n: usize, from: usize, corner: &[&[f64]]) {
    for (e, row) in rows.chunks(n).enumerate() {
        for (k, lane) in lanes.iter_mut().enumerate() {
            lane[e] = row[from + k];
        }
    }
    for j in 0..lanes.len() {
        let (before, rest) = lanes.split_at_mut(j);
        let mut s = rest[0];
        for (lane, &f) in before.iter().zip(corner[j]) {
            less(&mut s, f, lane);
        }
        let pivot = corner[j][j];
        for v in &mut s {
            *v /= pivot;
        }
        rest[0] = s;
    }
    for (e, row) in rows.chunks_mut(n).enumerate() {
        for (k, lane) in lanes.iter().enumerate() {
            row[from + k] = lane[e];
        }
    }
}

/// `s -= f * lane`, entry by entry.
#[inline(always)]
fn less(s: &mut Lane, f: f64, lane: &Lane) {
    for (v, l) in s.iter_mut().zip(lane) {
        *v -= f * l;
    }
}

/// Takes the panel `from..to` off the columns after it, in up to [`TALL`]
/// rows, the first of them `first` under the panel. It goes a whole
/// [`Lane`] at a time, so a little past the diagonal.
fn take_off(rows: &mut [f64], pack: &[Lane], n: usize, from: usize, to: usize, first: usize) {
    let w = to - from;
    let last = first + rows.len() / n - 1;
    for (g, lanes) in pack.chunks(w).enumerate().take(last / WIDE + 1) {
        let at = to + g * WIDE;
        let end = (at + WIDE).min(n);
        if rows.len() == TALL * n && end == at + WIDE {
            let mut each = rows.chunks_exact_mut(n);
            let mut c: [&mut [f64]; TALL] =
                std::array::from_fn(|_| each.next().expect("as many rows"));
            let mut s: [Lane; TALL] =
                std::array::from_fn(|t| c[t][at..end].try_into().expect("a lane"));
            {
                let f: [&[f64]; TALL] = std::array::from_fn(|t| &c[t][from..to]);
                for (k, lane) in lanes.iter().enumerate() {
                    for t in 0..TALL {
                        less(&mut s[t], f[t][k], lane);
                    }
                }
            }
            for (row, s) in c.iter_mut().zip(&s) {
                row[at..end].copy_from_slice(s);
            }
        } else {
            for row in rows.chunks_mut(n) {
                let mut s = [0.0; WIDE];
                s[..end - at].copy_from_slice(&row[at..end]);
                for (lane, &f) in lanes.iter().zip(&row[from..to]) {
                    less(&mut s, f, lane);
                }
                row[at..end].copy_from_slice(&s[..end - at]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryukei_testkit::Lcg;

    /// The textbook's three loops, whose bits [`cholesky_solve`] keeps:
    /// what the solver ran before #2729.
    fn textbook(a: &Mat, b: &[f64]) -> Option<Vec<f64>> {
        let n = a.rows;
        let mut l = Mat::zeros(n, n);
        for i in 0..n {
            for j in 0..=i {
                let mut s = a.at(i, j);
                for k in 0..j {
                    s -= l.at(i, k) * l.at(j, k);
                }
                if i == j {
                    if s.is_nan() || s <= 0.0 {
                        return None;
                    }
                    *l.at_mut(i, i) = math::sqrt(s);
                } else {
                    *l.at_mut(i, j) = s / l.at(j, j);
                }
            }
        }
        let mut y = vec![0.0; n];
        for i in 0..n {
            let mut s = b[i];
            for k in 0..i {
                s -= l.at(i, k) * y[k];
            }
            y[i] = s / l.at(i, i);
        }
        let mut x = vec![0.0; n];
        for i in (0..n).rev() {
            let mut s = y[i];
            for k in i + 1..n {
                s -= l.at(k, i) * x[k];
            }
            x[i] = s / l.at(i, i);
        }
        Some(x)
    }

    fn random(g: &mut Lcg, rows: usize, cols: usize) -> Mat {
        Mat {
            rows,
            cols,
            data: (0..rows * cols).map(|_| g.next_f64(-1.0, 1.0)).collect(),
        }
    }

    /// `n` equations as bodies on one free body give them: each its own
    /// variable and the six they share, damped as a step is.
    fn shared(g: &mut Lcg, n: usize, damp: f64) -> Mat {
        let mut jac = Mat::zeros(n, n + 6);
        for i in 0..n {
            for k in 0..6 {
                *jac.at_mut(i, k) = g.next_f64(-1.0, 1.0);
            }
            *jac.at_mut(i, 6 + i) = g.next_f64(-1.0, 1.0);
        }
        let mut a = jac.gram();
        for i in 0..n {
            *a.at_mut(i, i) += damp;
        }
        a
    }

    fn bits(x: Option<Vec<f64>>) -> Option<Vec<u64>> {
        x.map(|x| x.iter().map(|v| v.to_bits()).collect())
    }

    #[track_caller]
    fn same(a: Mat, b: &[f64]) -> bool {
        let (n, before) = (a.rows, bits(textbook(&a, b)));
        let solved = before.is_some();
        assert!(bits(cholesky_solve(a, b)) == before, "{n} equations");
        solved
    }

    #[test]
    fn cholesky_solves() {
        let mut g = Lcg::new(1);
        for n in 1..8 {
            let a = random(&mut g, n, n + 2).gram();
            let x: Vec<f64> = (0..n).map(|_| g.next_f64(-1.0, 1.0)).collect();
            let b = a.mul_vec(&x);
            let got = cholesky_solve(a, &b).unwrap();
            for (u, v) in got.iter().zip(&x) {
                assert!((u - v).abs() < 1e-9, "{u} vs {v}");
            }
        }
        // Singular: refused.
        let a = random(&mut g, 3, 2).gram();
        assert!(cholesky_solve(a, &[1.0, 1.0, 1.0]).is_none());
        assert_eq!(cholesky_solve(Mat::zeros(0, 0), &[]), Some(vec![]));
    }

    /// Every size about the edges of a panel, a lane and a tile, and
    /// enough rows for the threads.
    #[test]
    fn panels_keep_the_textbooks_bits() {
        let mut g = Lcg::new(2729);
        let sizes = (1..=PANEL + 2 * WIDE + 1).chain([127, 128, 129, 200, SHARED + PANEL + 5]);
        for n in sizes {
            let b: Vec<f64> = (0..n).map(|_| g.next_f64(-1.0, 1.0)).collect();
            assert!(same(shared(&mut g, n, 1e-6), &b), "{n} equations");
            assert!(same(random(&mut g, n, n + 2).gram(), &b), "{n} equations");
        }
    }

    /// One thread or several.
    #[test]
    fn threads_change_no_bit() {
        let mut g = Lcg::new(3);
        let n = SHARED + 2 * PANEL + 3;
        let a = shared(&mut g, n, 1e-9);
        let b: Vec<f64> = (0..n).map(|_| g.next_f64(-1.0, 1.0)).collect();
        let on = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
            let pool = pool.build().unwrap();
            bits(pool.install(|| cholesky_solve(a.clone(), &b)))
        };
        let one = on(1);
        assert!(one.is_some() && one == on(3) && one == on(8));
    }

    /// What the textbook refuses is refused, wherever the pivot is, and
    /// what it lets through with an entry too large is let through alike.
    #[test]
    fn refusals_are_the_textbooks() {
        let mut g = Lcg::new(4);
        for n in [5, 70, 150] {
            let b: Vec<f64> = (0..n).map(|_| g.next_f64(-1.0, 1.0)).collect();
            for at in [0, n / 2, n - 1] {
                for v in [0.0, -1.0, f64::NAN] {
                    let mut a = shared(&mut g, n, 1e-6);
                    *a.at_mut(at, at) = v;
                    assert!(!same(a, &b), "{n} equations, {v} at {at}");
                }
                let mut a = shared(&mut g, n, 1e-6);
                *a.at_mut(at, at) = 1e300;
                same(a, &b);
            }
        }
    }
}
