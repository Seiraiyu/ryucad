//! Scratch: review probe, not for merging. The solver's factorization held
//! to the three loops it replaced, on matrices drawn at random.
use rayon::prelude::*;
use ryukei_testkit::Lcg;
use ryusketch::core::{cholesky::cholesky_solve, linalg::Mat};

fn old(a: &Mat, b: &[f64]) -> Option<Vec<f64>> {
    let n = a.rows;
    let mut l = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..=i {
            let mut s = a.at(i, j);
            for k in 0..j { s -= l.at(i, k) * l.at(j, k); }
            if i == j {
                if s.is_nan() || s <= 0.0 { return None; }
                *l.at_mut(i, i) = ryukei::math::sqrt(s);
            } else { *l.at_mut(i, j) = s / l.at(j, j); }
        }
    }
    let mut y = vec![0.0; n];
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i { s -= l.at(i, k) * y[k]; }
        y[i] = s / l.at(i, i);
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = y[i];
        for k in i + 1..n { s -= l.at(k, i) * x[k]; }
        x[i] = s / l.at(i, i);
    }
    Some(x)
}
fn bits(x: &Option<Vec<f64>>) -> Option<Vec<u64>> {
    // Any NaN is a NaN: its payload is no part of the claim.
    x.as_ref().map(|x| x.iter().map(|v| if v.is_nan() { 1 } else { v.to_bits() }).collect())
}
/// A matrix: kinds 0 dense, 1 star, 2 nearly singular, 3 wide scales, 4 tiny,
/// 5 huge, 6 a bad entry off the diagonal, 7 a bad pivot late.
fn draw(g: &mut Lcg, n: usize, kind: u64) -> Mat {
    let cols = match kind { 2 => n.max(2) - 1, _ => n + 6 };
    let mut j = Mat::zeros(n, cols);
    for i in 0..n {
        if matches!(kind, 1 | 6 | 7) || n > 300 {
            for k in 0..6.min(cols) { *j.at_mut(i, k) = g.next_f64(-1.0, 1.0); }
            for _ in 0..4 { let k = (g.next_u64() >> 20) as usize % cols; *j.at_mut(i, k) = g.next_f64(-1.0, 1.0); }
            if i < cols { *j.at_mut(i, i) = g.next_f64(0.1, 1.0); }
        } else {
            for k in 0..cols { *j.at_mut(i, k) = g.next_f64(-1.0, 1.0); }
        }
        let s = match kind { 3 => 2f64.powi((g.next_u64() >> 40) as i32 % 200 - 100), 4 => 2f64.powi(-530), 5 => 2f64.powi(505), _ => 1.0 };
        for k in 0..cols { *j.at_mut(i, k) *= s; }
    }
    let mut a = j.gram();
    let damp = match kind { 2 => [0.0, 1e-18, 1e-15, 1e-12][(g.next_u64() >> 30) as usize % 4], 4 | 5 => 0.0, _ => 1e-9 };
    for i in 0..n { *a.at_mut(i, i) += damp; }
    let at = |g: &mut Lcg| (g.next_u64() >> 20) as usize % n;
    if kind == 6 {
        let (p, q) = (at(g), at(g));
        let v = [f64::INFINITY, f64::NAN, 1e200, -0.0][(g.next_u64() >> 30) as usize % 4];
        *a.at_mut(p.max(q), p.min(q)) = v;
    }
    if kind == 7 { let p = n - 1 - at(g) % n.min(9); *a.at_mut(p, p) -= 10.0; }
    a
}

#[test]
fn rv_same_bits() {
    let most: u64 = std::env::var("RV_N").map_or(6000, |v| v.parse().unwrap());
    let pools: Vec<_> = [1, 2, 3, 5, 8, 16].iter().map(|&t| rayon::ThreadPoolBuilder::new().num_threads(t).build().unwrap()).collect();
    let (mut solved, mut refused, mut h, mut by) = (0, 0, 0xcbf29ce484222325u64, [0u32; 8]);
    for s in 0..most {
        let mut g = Lcg::new(s.wrapping_mul(0x9e3779b97f4a7c15));
        g.next_u64();
        let kind = s % 8;
        let n = match s % 40 {
            39 => 500 + (g.next_u64() >> 20) as usize % 700,
            k if k > 30 => 100 + (g.next_u64() >> 20) as usize % 300,
            _ => 1 + (g.next_u64() >> 20) as usize % 150,
        };
        let a = draw(&mut g, n, kind);
        let b: Vec<f64> = (0..n).map(|_| g.next_f64(-1.0, 1.0)).collect();
        let want = bits(&old(&a, &b));
        for (k, p) in pools.iter().enumerate() {
            if n < 500 && k != (s % 6) as usize { continue; }
            let got = bits(&p.install(|| cholesky_solve(a.clone(), &b)));
            assert!(got == want, "seed {s}, kind {kind}, {n} rows, pool {k}");
        }
        match &want {
            Some(x) => { solved += 1; by[kind as usize] += 1; for v in x { h = (h ^ v).wrapping_mul(0x100000001b3); } }
            None => { refused += 1; h = h.wrapping_mul(0x100000001b3) ^ 7; }
        }
    }
    println!("RV same: {solved} solved {by:?}, {refused} refused, hash {h:016x}");
}

/// Called from inside rayon, many at once, nested, and from plain threads
/// while the pool is full: it ends, with the same bits.
#[test]
fn rv_inside_rayon() {
    let mut g = Lcg::new(99);
    let all: Vec<(Mat, Vec<f64>)> = [600, 640, 700, 577, 900, 64, 300, 1100].iter().map(|&n| {
        (draw(&mut g, n, 1), (0..n).map(|_| g.next_f64(-1.0, 1.0)).collect())
    }).collect();
    let t = std::time::Instant::now();
    let want: Vec<_> = all.iter().map(|(a, b)| bits(&old(a, b))).collect();
    println!("RV old, one after another: {:.3} s", t.elapsed().as_secs_f64());
    let t = std::time::Instant::now();
    for (i, (a, b)) in all.iter().enumerate() { assert!(bits(&cholesky_solve(a.clone(), b)) == want[i]); }
    println!("RV new, one after another: {:.3} s", t.elapsed().as_secs_f64());
    for threads in [1, 2, 4, 8] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        let t = std::time::Instant::now();
        pool.install(|| (0..64usize).into_par_iter().for_each(|i| { let (a, _) = &all[i % 8]; let b = &all[i % 8].1; assert!(bits(&old(a, b)) == want[i % 8]); }));
        let was = t.elapsed().as_secs_f64();
        let t = std::time::Instant::now();
        pool.install(|| (0..64usize).into_par_iter().for_each(|i| {
            (0..2usize).into_par_iter().for_each(|_| { let (a, b) = &all[i % 8]; assert!(bits(&cholesky_solve(a.clone(), b)) == want[i % 8]); });
        }));
        println!("RV {threads} threads, 64 at once: old {was:.3} s, new, each twice, {:.3} s", t.elapsed().as_secs_f64());
    }
    std::thread::scope(|s| for k in 0..8 {
        let (all, want) = (&all, &want);
        s.spawn(move || for i in 0..16 { let (a, b) = &all[(i + k) % 8]; assert!(bits(&cholesky_solve(a.clone(), b)) == want[(i + k) % 8]); });
    });
    println!("RV threads done");
}
