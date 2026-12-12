//! Dense complex matrices, square, row-major: products, inverses and
//! solves by Gaussian elimination with partial pivoting, the pivot the
//! largest `|z|²` in its column and a tie going to the lowest row, so the
//! same matrix gives the same bits everywhere.

use crate::complex::C64;

#[derive(Clone, Debug, PartialEq)]
pub struct Mat {
    n: usize,
    a: Vec<C64>,
}

impl Mat {
    pub fn zeros(n: usize) -> Mat {
        Mat {
            n,
            a: vec![C64::ZERO; n * n],
        }
    }

    pub fn identity(n: usize) -> Mat {
        let mut m = Mat::zeros(n);
        for i in 0..n {
            m[(i, i)] = C64::ONE;
        }
        m
    }

    /// From its rows; every row must be `rows.len()` long.
    pub fn from_rows(rows: &[Vec<C64>]) -> Mat {
        let n = rows.len();
        let mut m = Mat::zeros(n);
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(r.len(), n, "a square matrix");
            for (j, v) in r.iter().enumerate() {
                m[(i, j)] = *v;
            }
        }
        m
    }

    pub fn diag(d: &[C64]) -> Mat {
        let mut m = Mat::zeros(d.len());
        for (i, v) in d.iter().enumerate() {
            m[(i, i)] = *v;
        }
        m
    }

    pub fn n(&self) -> usize {
        self.n
    }

    pub fn mul(&self, o: &Mat) -> Mat {
        assert_eq!(self.n, o.n);
        let n = self.n;
        let mut m = Mat::zeros(n);
        for i in 0..n {
            for j in 0..n {
                let mut s = C64::ZERO;
                for k in 0..n {
                    s += self[(i, k)] * o[(k, j)];
                }
                m[(i, j)] = s;
            }
        }
        m
    }

    pub fn add(&self, o: &Mat) -> Mat {
        let mut m = self.clone();
        for (x, y) in m.a.iter_mut().zip(&o.a) {
            *x += *y;
        }
        m
    }

    pub fn sub(&self, o: &Mat) -> Mat {
        let mut m = self.clone();
        for (x, y) in m.a.iter_mut().zip(&o.a) {
            *x = *x - *y;
        }
        m
    }

    pub fn transpose(&self) -> Mat {
        let mut m = Mat::zeros(self.n);
        for i in 0..self.n {
            for j in 0..self.n {
                m[(j, i)] = self[(i, j)];
            }
        }
        m
    }

    /// The conjugate transpose.
    pub fn adjoint(&self) -> Mat {
        let mut m = self.transpose();
        for x in &mut m.a {
            *x = x.conj();
        }
        m
    }

    /// `X` with `self · X = b`, or `None` when a column has no non-zero
    /// pivot (the matrix is singular).
    pub fn solve(&self, b: &Mat) -> Option<Mat> {
        let n = self.n;
        let mut a = self.clone();
        let mut x = b.clone();
        for col in 0..n {
            let mut p = col;
            let mut best = a[(col, col)].norm2();
            for r in col + 1..n {
                let v = a[(r, col)].norm2();
                if v > best {
                    best = v;
                    p = r;
                }
            }
            if best == 0.0 || !best.is_finite() {
                return None;
            }
            if p != col {
                for j in 0..n {
                    a.a.swap(col * n + j, p * n + j);
                    x.a.swap(col * n + j, p * n + j);
                }
            }
            let d = a[(col, col)];
            for r in col + 1..n {
                let f = a[(r, col)] / d;
                if f == C64::ZERO {
                    continue;
                }
                for j in col..n {
                    let v = a[(col, j)];
                    a[(r, j)] = a[(r, j)] - f * v;
                }
                for j in 0..n {
                    let v = x[(col, j)];
                    x[(r, j)] = x[(r, j)] - f * v;
                }
            }
        }
        for col in (0..n).rev() {
            let d = a[(col, col)];
            for j in 0..n {
                let mut s = x[(col, j)];
                for k in col + 1..n {
                    s = s - a[(col, k)] * x[(k, j)];
                }
                x[(col, j)] = s / d;
            }
        }
        Some(x)
    }

    pub fn inverse(&self) -> Option<Mat> {
        self.solve(&Mat::identity(self.n))
    }

    /// The eigenvalues of a Hermitian matrix, ascending, by cyclic Jacobi
    /// rotations: sweeps in a fixed order until every off-diagonal entry
    /// is below `1e-30` of the matrix's norm, at most 64 sweeps.
    pub fn hermitian_eigenvalues(&self) -> Vec<f64> {
        let n = self.n;
        let mut h = self.clone();
        let scale: f64 = h.a.iter().map(|z| z.norm2()).sum();
        for _ in 0..64 {
            let mut off = 0.0;
            for p in 0..n {
                for q in p + 1..n {
                    off += h[(p, q)].norm2();
                }
            }
            if off <= 1e-30 * scale {
                break;
            }
            for p in 0..n {
                for q in p + 1..n {
                    let hpq = h[(p, q)];
                    let m = hpq.abs();
                    if m == 0.0 {
                        continue;
                    }
                    let ph = hpq.scale(1.0 / m);
                    let tau = (h[(q, q)].re - h[(p, p)].re) / (2.0 * m);
                    let t = if tau >= 0.0 {
                        1.0 / (tau + ryu_math::sqrt(1.0 + tau * tau))
                    } else {
                        -1.0 / (-tau + ryu_math::sqrt(1.0 + tau * tau))
                    };
                    let c = 1.0 / ryu_math::sqrt(1.0 + t * t);
                    let s = t * c;
                    // H ← H·J, J's columns p and q.
                    for i in 0..n {
                        let (hp, hq) = (h[(i, p)], h[(i, q)]);
                        h[(i, p)] = hp.scale(c) - (ph.conj() * hq).scale(s);
                        h[(i, q)] = (ph * hp).scale(s) + hq.scale(c);
                    }
                    // H ← Jᴴ·H, rows p and q.
                    for j in 0..n {
                        let (hp, hq) = (h[(p, j)], h[(q, j)]);
                        h[(p, j)] = hp.scale(c) - (ph * hq).scale(s);
                        h[(q, j)] = (ph.conj() * hp).scale(s) + hq.scale(c);
                    }
                    h[(p, q)] = C64::ZERO;
                    h[(q, p)] = C64::ZERO;
                    h[(p, p)].im = 0.0;
                    h[(q, q)].im = 0.0;
                }
            }
        }
        let mut e: Vec<f64> = (0..n).map(|i| h[(i, i)].re).collect();
        e.sort_by(f64::total_cmp);
        e
    }

    /// The largest singular value: the square root of the largest
    /// eigenvalue of `selfᴴ·self`.
    pub fn max_singular_value(&self) -> f64 {
        let e = self.adjoint().mul(self).hermitian_eigenvalues();
        ryu_math::sqrt(e.last().copied().unwrap_or(0.0).max(0.0))
    }
}

impl std::ops::Index<(usize, usize)> for Mat {
    type Output = C64;
    fn index(&self, (i, j): (usize, usize)) -> &C64 {
        &self.a[i * self.n + j]
    }
}

impl std::ops::IndexMut<(usize, usize)> for Mat {
    fn index_mut(&mut self, (i, j): (usize, usize)) -> &mut C64 {
        &mut self.a[i * self.n + j]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded(n: usize, seed: u64) -> Mat {
        let mut x = seed;
        let mut next = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
        };
        let mut m = Mat::zeros(n);
        for i in 0..n {
            for j in 0..n {
                m[(i, j)] = C64::new(next(), next());
            }
        }
        m
    }

    fn close(a: &Mat, b: &Mat, tol: f64) -> bool {
        a.a.iter().zip(&b.a).all(|(x, y)| (*x - *y).abs() < tol)
    }

    #[test]
    fn random_systems_solve_against_their_products() {
        for seed in 1..40 {
            let n = 1 + (seed as usize % 7);
            let a = seeded(n, seed);
            let x = seeded(n, seed + 1000);
            let b = a.mul(&x);
            let got = a.solve(&b).expect("a random matrix is regular");
            assert!(close(&got, &x, 1e-9), "seed {seed}");
            assert!(close(
                &a.mul(&a.inverse().unwrap()),
                &Mat::identity(n),
                1e-9
            ));
        }
    }

    #[test]
    fn a_singular_matrix_has_no_solve() {
        let a = Mat::from_rows(&[vec![C64::ONE, C64::ONE], vec![C64::ONE, C64::ONE]]);
        assert_eq!(a.inverse(), None);
    }

    #[test]
    fn hermitian_eigenvalues_match_trace_and_a_known_spectrum() {
        // U·diag(1, 2, 5)·Uᴴ for a unitary U from a Householder reflector.
        let v = [C64::new(0.3, 0.1), C64::new(-0.5, 0.2), C64::new(0.4, -0.6)];
        let nv: f64 = v.iter().map(|z| z.norm2()).sum();
        let mut u = Mat::identity(3);
        for i in 0..3 {
            for j in 0..3 {
                u[(i, j)] = u[(i, j)] - (v[i] * v[j].conj()).scale(2.0 / nv);
            }
        }
        let d = Mat::diag(&[C64::real(1.0), C64::real(2.0), C64::real(5.0)]);
        let h = u.mul(&d).mul(&u.adjoint());
        let e = h.hermitian_eigenvalues();
        for (got, want) in e.iter().zip([1.0, 2.0, 5.0]) {
            assert!((got - want).abs() < 1e-12, "{e:?}");
        }
        for seed in 1..20 {
            let a = seeded(5, seed);
            let h = a.adjoint().mul(&a);
            let e = h.hermitian_eigenvalues();
            let tr: f64 = (0..5).map(|i| h[(i, i)].re).sum();
            assert!((e.iter().sum::<f64>() - tr).abs() < 1e-10);
            assert!(e[0] > -1e-12);
        }
    }

    #[test]
    fn a_unitary_matrix_has_singular_values_of_one() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let u = Mat::from_rows(&[
            vec![C64::real(s), C64::new(0.0, s)],
            vec![C64::new(0.0, s), C64::real(s)],
        ]);
        assert!((u.max_singular_value() - 1.0).abs() < 1e-14);
        assert!((u.scale_for_test(1.2).max_singular_value() - 1.2).abs() < 1e-14);
    }

    impl Mat {
        fn scale_for_test(&self, k: f64) -> Mat {
            let mut m = self.clone();
            for x in &mut m.a {
                *x = x.scale(k);
            }
            m
        }
    }
}
