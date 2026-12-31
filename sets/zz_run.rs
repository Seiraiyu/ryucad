#![allow(warnings)]
//! `turns::turn` proved on known answers (`known`), and run on the spline edges that `$WANT` made the sets print (`judge`,
//! files in `$FROM`): one line an edge that runs back or is marked by a coarse step.
#[path = "turns/mod.rs"] mod turns;
use ryukei::geom::{KnotVector, NurbsCurve, Point3};
use core::f64::consts::TAU;

/// A closed cubic round the unit circle, its control angles stepping back by `back` once, started at control point `start`.
fn ring(n: usize, back: f64, start: usize, reversed: bool) -> NurbsCurve {
    let mut a: Vec<f64> = (0..n).map(|i| TAU * i as f64 / n as f64).collect();
    if back != 0.0 { let i = n / 2; a[i + 1] = a[i] - back; a[i + 2] = a[i] + back; }
    a.rotate_left(start);
    if reversed { a.reverse(); }
    let p = a.iter().map(|t| Point3::new(ryukei::math::cos(*t), ryukei::math::sin(*t), 0.0)).collect();
    NurbsCurve::new(KnotVector::periodic(3, &(0..=n).map(|i| i as f64).collect::<Vec<_>>(), &vec![1; n + 1]).unwrap(), p, None).unwrap()
}

/// Whether the angle round the circle ever falls back, by more than rounding, over the interval (rises, for a reversed ring).
fn falls(c: &NurbsCurve, [a, b]: [f64; 2], way: f64) -> f64 {
    let ang = |t: f64| { let p = c.point(t); ryukei::math::atan2(p.y, p.x) };
    let n = 20_000; let (mut last, mut sum, mut top, mut worst) = (ang(a), 0.0f64, 0.0f64, 0.0f64);
    for i in 1..=n { let t = ang(a + (b - a) * i as f64 / n as f64); let mut s = t - last; if s > TAU / 2.0 { s -= TAU } if s < -TAU / 2.0 { s += TAU }
        sum += way * s; last = t; top = top.max(sum); worst = worst.max(top - sum); }
    worst
}

#[test] fn known() {
    let (mut n, mut wrong, mut backs, mut unsure) = (0, 0, 0, 0);
    for count in [12usize, 24] { for back in [0.0, 0.05, 0.15, 0.3] { for start in [0, 1, count / 3, count / 2, count - 2] { for rev in [false, true] {
        let c = ring(count, back, start, rev); let l = count as f64;
        for r in [[0.0, l], [0.0, l / 2.0], [l / 2.0, l], [0.75 * l, 1.25 * l], [0.9 * l, 1.9 * l], [0.2 * l, 0.4 * l], [0.61 * l, 0.83 * l], [1.1 * l, 1.45 * l]] {
            let fall = falls(&c, r, if rev { -1.0 } else { 1.0 }); let truth = fall > 1e-9; let t = turns::turn(&c, r);
            n += 1; backs += truth as usize;
            if t.cannot_tell() { unsure += 1; println!("CANNOT TELL n{count} back{back} start{start} rev{rev} {r:?}: falls {fall:.2e}, {t:?}"); } else if truth != t.runs_back() { wrong += 1; println!("DIFFERS n{count} back{back} start{start} rev{rev} {r:?}: falls {fall:.2e}, {t:?}"); }
        } } } } }
    println!("KNOWN {n} cases, {backs} run back, {unsure} it can't tell, {wrong} differ");
}

/// The ring with one tiny span: `size` radians, the curve stepping back over it, or on (`back` false).
fn nick(n: usize, size: f64, back: bool, start: usize, reversed: bool) -> NurbsCurve {
    let h = TAU / n as f64; let i = n / 2; let w = size / h;
    // knots 1 apart but for one short span after knot i; control points at the knots' averages, so the ring is even
    let mut k = vec![0.0f64]; for j in 0..n { let l = if j == i { w } else { 1.0 }; k.push(k[j] + l); }
    let last = k[n]; let at = |j: i64| { let q = j.div_euclid(n as i64); k[j.rem_euclid(n as i64) as usize] + q as f64 * last };
    let r = TAU / last; let mut a: Vec<f64> = (0..n as i64).map(|j| (at(j + 1) + at(j + 2) + at(j + 3)) / 3.0 * r).collect();
    // the two control points that lie w/3 apart about the short span: swapped past each other, the curve runs back there
    let near = (0..n).min_by(|x, y| { let g = |x: usize| (a[(x + 1) % n] - a[x]).rem_euclid(TAU); g(*x).total_cmp(&g(*y)) }).unwrap();
    if back { let g = (a[near + 1] - a[near]); a[near] += 2.0 * g + 2.0 * size; a[near + 1] -= 2.0 * g + 2.0 * size; }
    let _ = start; let mut knots = k.clone(); if reversed { a.reverse(); a.rotate_right(0); knots = k.iter().rev().map(|x| last - x).collect(); a.rotate_left(n - 3 + 3 - 3); }
    let p = a.iter().map(|t| Point3::new(ryukei::math::cos(*t), ryukei::math::sin(*t), 0.0)).collect();
    NurbsCurve::new(KnotVector::periodic(3, &knots, &vec![1; n + 1]).unwrap(), p, None).unwrap()
}

/// `falls`, sampled over every span alike, so a tiny one isn't passed over.
fn falls_by_span(c: &NurbsCurve, r: [f64; 2]) -> f64 {
    let ang = |t: f64| { let p = c.point(t); ryukei::math::atan2(p.y, p.x) }; let at = turns::steps(c, r);
    let mut best = f64::INFINITY; for way in [1.0, -1.0] { let (mut last, mut sum, mut top, mut worst) = (ang(at[0]), 0.0f64, 0.0f64, 0.0f64);
        for w in at.windows(2) { for i in 1..=200 { let t = ang(w[0] + (w[1] - w[0]) * i as f64 / 200.0); let mut s = t - last; if s > TAU / 2.0 { s -= TAU } if s < -TAU / 2.0 { s += TAU } sum += way * s; last = t; top = top.max(sum); worst = worst.max(top - sum); } } best = best.min(worst); } best
}

#[test] fn known_tiny() {
    let (mut n, mut wrong, mut backs, mut small) = (0, 0, 0, 0);
    for count in [12usize, 24] { for size in [1e-9, 3e-9, 1e-6, 1e-4] { for back in [false, true] {
        let c = nick(count, size, back, 0, false); let [a, b] = c.domain(); let l = b - a;
        for (f, g) in [(0.0, 1.0), (0.1, 0.9), (0.3, 0.8), (0.55, 0.95), (0.7, 1.45), (0.75, 1.75), (0.0, 0.3)] {
            let r = [a + f * l, a + g * l]; let fall = falls_by_span(&c, r); let truth = fall > 1e-10; let t = turns::turn(&c, r); n += 1; backs += truth as usize;
            if (1e-14..1e-10).contains(&fall) { small += 1; }
            if truth != t.runs_back() { wrong += 1; println!("DIFFERS tiny n{count} size{size:e} back{back} {r:?}: falls {fall:.2e}, {t:?}"); }
        } } } }
    println!("KNOWN tiny {n} cases, {backs} run back, {wrong} differ, {small} fall by less than 1e-10");
}

#[test] fn judge() {
    let Ok(dir) = std::env::var("FROM") else { return };
    let num = |s: &str| s.split(',').filter(|x| !x.is_empty()).map(|x| f64::from_bits(u64::from_str_radix(x, 16).unwrap())).collect::<Vec<_>>();
    let files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    std::thread::scope(|s| for f in &files { s.spawn(move || {
        for l in String::from_utf8_lossy(&std::fs::read(f).unwrap()).lines().filter(|l| l.starts_with("WC ")) {
            let w: Vec<&str> = l.split(' ').collect(); let i = num(w[4]); let i = [i[0], i[1]]; let deg = w[5].parse().unwrap(); let k = num(w[7]);
            let m: Vec<usize> = w[8].split(',').map(|x| x.parse().unwrap()).collect();
            let k = if w[6] == "true" { KnotVector::periodic(deg, &k, &m) } else { KnotVector::clamped(deg, &k, &m) }.unwrap();
            let p = num(w[9]).chunks(3).map(|p| Point3::new(p[0], p[1], p[2])).collect();
            let c = NurbsCurve::new(k, p, Some(num(w[10]))).unwrap();
            let t = turns::turn(&c, i); if t.runs_back() || t.coarse || t.cannot_tell() {
                println!("EDGE {} {} {} degree {deg} {} coarse {} tight {:.1} both {:.1}{}", w[1], w[2], w[3], if t.runs_back() { "BACK" } else if t.cannot_tell() { "END" } else { "fine" }, t.coarse, t.tight.to_degrees(), t.both.to_degrees(), if t.kink { " kink" } else { "" });
            }
        } }); });
}
