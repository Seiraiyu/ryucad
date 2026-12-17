//! The sparse solver against dense Gaussian elimination with partial
//! pivoting, over seeded random sparse matrices, real and complex: random
//! patterns of 5 to 30 % density, n from 1 to 60, many diagonals zero.
//! Each matrix is a row permutation of a diagonally dominant one, so it
//! is non-singular and well conditioned by construction.

use ryu_spice::core::C64;
use ryu_spice::matrix::{Pattern, Scalar, Sparse};

const SEEDS: u64 = 200;

/// Knuth's MMIX linear congruential generator: the same numbers
/// everywhere, with no dependency.
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Lcg {
        let mut g = Lcg(seed ^ 0x9e37_79b9_7f4a_7c15);
        g.next();
        g
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    /// Uniform in [0, 1).
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [-1, 1).
    fn signed(&mut self) -> f64 {
        2.0 * self.unit() - 1.0
    }

    /// Uniform in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The scalars the solver works in, as the tests need them.
trait Num: Scalar {
    fn random(g: &mut Lcg) -> Self;
    fn from_f64(x: f64) -> Self;
    fn bits(self) -> (u64, u64);
}

impl Num for f64 {
    fn random(g: &mut Lcg) -> f64 {
        g.signed()
    }
    fn from_f64(x: f64) -> f64 {
        x
    }
    fn bits(self) -> (u64, u64) {
        (self.to_bits(), 0)
    }
}

impl Num for C64 {
    fn random(g: &mut Lcg) -> C64 {
        C64::new(g.signed(), g.signed())
    }
    fn from_f64(x: f64) -> C64 {
        C64::real(x)
    }
    fn bits(self) -> (u64, u64) {
        (self.re.to_bits(), self.im.to_bits())
    }
}

/// A random non-singular system: the dense matrix, its pattern and a
/// right-hand side.
struct System<T> {
    a: Vec<Vec<T>>,
    pattern: Pattern,
    b: Vec<T>,
}

fn system<T: Num>(seed: u64) -> System<T> {
    let mut g = Lcg::new(seed);
    let n = 1 + g.below(60);
    let density = 0.05 + 0.25 * g.unit();
    let mut d = vec![vec![T::ZERO; n]; n];
    for (i, row) in d.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (j, x) in row.iter_mut().enumerate() {
            if i != j && g.unit() < density {
                *x = T::random(&mut g);
                sum += x.magnitude();
            }
        }
        // Dominant by at least 1, with either sign.
        let sign = if g.unit() < 0.5 { -1.0 } else { 1.0 };
        row[i] = T::from_f64(sign * (sum + 1.0 + g.unit()));
    }
    // A random permutation of the rows (Fisher-Yates): the diagonal
    // lands off the diagonal, leaving many zero diagonals.
    let mut perm: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        perm.swap(i, g.below(i + 1));
    }
    let a: Vec<Vec<T>> = perm.iter().map(|&k| d[k].clone()).collect();
    let mut pattern = Pattern::new(n);
    for (i, row) in a.iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            if *x != T::ZERO {
                pattern.insert(i, j);
            }
        }
    }
    let b = (0..n).map(|_| T::random(&mut g)).collect();
    System { a, pattern, b }
}

fn sparse<T: Num>(s: &System<T>) -> Sparse<T> {
    let mut m = Sparse::new(&s.pattern);
    load(&mut m, &s.a);
    m
}

fn load<T: Num>(m: &mut Sparse<T>, a: &[Vec<T>]) {
    m.clear();
    for (i, row) in a.iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            if *x != T::ZERO {
                m.add(i, j, *x);
            }
        }
    }
}

/// Dense Gaussian elimination with partial pivoting.
fn dense<T: Num>(mut a: Vec<Vec<T>>, mut b: Vec<T>) -> Vec<T> {
    let n = b.len();
    for k in 0..n {
        let p = (k..n)
            .max_by(|&x, &y| a[x][k].magnitude().total_cmp(&a[y][k].magnitude()))
            .unwrap();
        a.swap(k, p);
        b.swap(k, p);
        let (top, below) = a.split_at_mut(k + 1);
        let (btop, bbelow) = b.split_at_mut(k + 1);
        let pivot = &top[k];
        for (row, bi) in below.iter_mut().zip(bbelow) {
            let l = row[k] / pivot[k];
            for (x, &u) in row[k..].iter_mut().zip(&pivot[k..]) {
                *x = *x - l * u;
            }
            *bi = *bi - l * btop[k];
        }
    }
    let mut x = vec![T::ZERO; n];
    for k in (0..n).rev() {
        let mut s = b[k];
        for (&u, &xj) in a[k][k + 1..].iter().zip(&x[k + 1..]) {
            s = s - u * xj;
        }
        x[k] = s / a[k][k];
    }
    x
}

fn norm<T: Num>(v: &[T]) -> f64 {
    v.iter().map(|x| x.magnitude()).fold(0.0, f64::max)
}

/// `‖Ax − b‖∞ ≤ 1e-9·(‖A‖∞‖x‖∞ + ‖b‖∞)`, and `x` within 1e-9 of the dense
/// solution relative to its size (the matrices are well conditioned).
fn check<T: Num>(s: &System<T>, x: &[T], seed: u64) {
    let anorm =
        s.a.iter()
            .map(|row| row.iter().map(|v| v.magnitude()).sum::<f64>())
            .fold(0.0, f64::max);
    let r: Vec<T> =
        s.a.iter()
            .zip(&s.b)
            .map(|(row, &bi)| {
                let mut sum = T::ZERO;
                for (aij, xj) in row.iter().zip(x) {
                    sum = sum + *aij * *xj;
                }
                sum - bi
            })
            .collect();
    let bound = 1e-9 * (anorm * norm(x) + norm(&s.b));
    assert!(
        norm(&r) <= bound,
        "seed {seed}: residual {} > {bound}",
        norm(&r)
    );
    let want = dense(s.a.clone(), s.b.clone());
    let diff: Vec<T> = x.iter().zip(&want).map(|(g, w)| *g - *w).collect();
    assert!(
        norm(&diff) <= 1e-9 * norm(&want).max(1.0),
        "seed {seed}: {x:?} against {want:?}"
    );
}

fn solves<T: Num>() {
    for seed in 0..SEEDS {
        let s = system::<T>(seed);
        let mut m = sparse(&s);
        let mut x = s.b.clone();
        m.solve(&mut x)
            .unwrap_or_else(|j| panic!("seed {seed}: singular at {j}"));
        check(&s, &x, seed);
    }
}

#[test]
fn real_systems_solve_as_dense_elimination_does() {
    solves::<f64>();
}

#[test]
fn complex_systems_solve_as_dense_elimination_does() {
    solves::<C64>();
}

fn repeats<T: Num>() {
    for seed in 0..SEEDS {
        let s = system::<T>(seed);
        let mut m = sparse(&s);
        let mut first = s.b.clone();
        m.solve(&mut first).unwrap();
        load(&mut m, &s.a);
        let mut again = s.b.clone();
        m.solve(&mut again).unwrap();
        assert_eq!(m.orderings(), 1, "seed {seed}");
        let mut fresh = sparse(&s);
        let mut other = s.b.clone();
        fresh.solve(&mut other).unwrap();
        let bits = |v: &[T]| v.iter().map(|x| x.bits()).collect::<Vec<_>>();
        assert_eq!(bits(&first), bits(&again), "seed {seed}: reused");
        assert_eq!(bits(&first), bits(&other), "seed {seed}: fresh");
    }
}

#[test]
fn a_reused_order_repeats_a_solve_bit_for_bit() {
    repeats::<f64>();
    repeats::<C64>();
}

fn perturbed<T: Num>() {
    let mut searched = 0;
    for seed in 0..SEEDS {
        let s = system::<T>(seed);
        let mut m = sparse(&s);
        m.solve(&mut s.b.clone()).unwrap();
        // The next matrix of the same pattern, as another Newton iterate
        // gives: each row scaled by a factor in [1/16, 16), which keeps it
        // non-singular but can fail a reused pivot's threshold. The order
        // is reused or searched again, and the answer is right either way.
        let mut g = Lcg::new(seed + 10_000);
        let a: Vec<Vec<T>> =
            s.a.iter()
                .map(|row| {
                    let k = T::from_f64(ryu_math::pow(16.0, g.signed()));
                    row.iter().map(|&v| v * k).collect()
                })
                .collect();
        let t = System {
            a,
            pattern: s.pattern.clone(),
            b: s.b.clone(),
        };
        load(&mut m, &t.a);
        let mut x = t.b.clone();
        m.solve(&mut x).unwrap();
        searched += m.orderings() - 1;
        check(&t, &x, seed);
    }
    // Some reused orders fail and some hold: both paths are exercised.
    assert!(searched > 0 && searched < SEEDS as usize, "{searched}");
}

#[test]
fn a_reused_order_solves_changed_values() {
    perturbed::<f64>();
    perturbed::<C64>();
}
