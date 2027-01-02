use rayon::prelude::*;
use ryu_board::geom::Point;
use ryu_board::model::Polarity;
use ryu_board::testing::Lcg;
use ryu_copper::pi::{Problem, Sheet, Strip, Tap, solve};
use ryu_copper::poly::{Rings, merge_layer};
const MM: i64 = 1_000_000;
const G: f64 = 2000.0;
fn rect(x: i64, y: i64, z: i64, w: i64) -> Rings { Rings { rings: vec![vec![Point::new(x, y), Point::new(z, y), Point::new(z, w), Point::new(x, w)]], bound: 0 } }
fn caps(a: Point, b: Point, w: i64) -> Rings {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let t = dy.atan2(dx); let r = w as f64 / 2.0; let mut v = vec![];
    for (c, o) in [(b, -0.5), (a, 0.5)] { for k in 0..=12 { let u = t + std::f64::consts::PI * (o + k as f64 / 12.0); v.push(Point::new(c.x + (r * u.cos()).round() as i64, c.y + (r * u.sin()).round() as i64)); } }
    v.dedup(); Rings { rings: vec![v], bound: 0 }
}
struct Case { g: i64, strips: Vec<(Vec<Point>, i64)> }
fn pours(g: i64) -> Vec<Rings> { vec![rect(-3 * MM, -2 * MM, -g, 2 * MM), rect(g, -2 * MM, 3 * MM, 2 * MM)] }
fn run(c: &Case, h: i64, flat: bool) -> Option<(f64, Vec<f64>)> {
    let mut parts: Vec<_> = pours(c.g).into_iter().map(|r| (Polarity::Positive, r)).collect();
    if flat { for (p, w) in &c.strips { for s in p.windows(2) { parts.push((Polarity::Positive, caps(s[0], s[1], *w))); } } }
    let strips = if flat { vec![] } else { c.strips.iter().map(|(p, w)| Strip { layer: 0, path: p.clone(), width_nm: *w, g_square: G }).collect() };
    let n = 3 * MM / h; // over the middle 3 mm of each far edge
    let at = |x: i64| (0..n).map(move |k| Tap { at: Point::new(x, -3 * MM / 2 + k * h + h / 2), layer: 0 });
    let p = Problem { sheets: vec![Sheet { layer: 0, copper: merge_layer(&parts, &[]), g_square: G, origin: Some(Point::new(-3 * MM, -3 * MM)) }], strips, barrels: vec![],
        sources: at(-3 * MM + h / 2).map(|t| (t, 1.0)).collect(), loads: at(3 * MM - h / 2).map(|t| (t, 1.0 / n as f64)).collect(), cell_nm: h, reach_nm: 1, max_nodes: 4_000_000 };
    let s = solve(&p).ok()?; let v: Option<Vec<f64>> = s.loads.iter().copied().collect(); let v = v?;
    Some(((1.0 - v.iter().sum::<f64>() / v.len() as f64) * G, s.strips))
}
fn case(seed: u64) -> Case {
    let mut r = Lcg::new(seed); let g = r.range(2, 15) * 50_000; let n = r.range(1, 3); let mut strips = vec![];
    let mode = r.range(0, 2);
    for k in 0..n {
        let w = r.range(1, 20) * 100_000;
        let m = r.range(2, 4);
        // Ends near the pours' edges or near each other, x growing.
        let (lo, hi) = if n == 1 || mode == 0 { (-g - MM, g + MM) } else { let s = 2 * (g + 400_000) / n; (-g - 400_000 + k * s - 250_000, -g - 400_000 + (k + 1) * s + 250_000) };
        let mut xs: Vec<i64> = (0..m).map(|_| r.range(lo, hi)).collect(); xs.sort(); if mode == 1 || n == 1 { xs[0] = lo + r.range(0, 900_000).min(hi - lo); xs[m as usize - 1] = hi - r.range(0, 300_000); xs.sort(); }
        let y = r.range(-600_000, 600_000); let sp = if r.range(0, 1) == 0 { 150_000 } else { 900_000 };
        strips.push((xs.into_iter().map(|x| Point::new(x, y + r.range(-sp, sp))).collect::<Vec<_>>(), w));
    }
    Case { g, strips }
}
/// Strips that alone span some x between the pours, by their centrelines.
fn alone(c: &Case) -> Vec<usize> {
    let mut out = std::collections::BTreeSet::new(); let mut x = -c.g + 5_000;
    while x < c.g - 5_000 {
        let on: Vec<usize> = (0..c.strips.len()).filter(|&k| { let (p, w) = &c.strips[k]; p[0].x - w / 2 <= x && x <= p[p.len() - 1].x + w / 2 }).collect();
        if let [k] = on[..] { let (p, w) = &c.strips[k]; let (a, b) = (p[0].x, p[p.len() - 1].x);
            // Well inside one segment, no other near.
            if a + 5_000 < x && x < b - 5_000 { let near: Vec<_> = p.windows(2).filter(|s| sd(x, s[0], s[1]) <= w / 2).collect(); if near.len() == 1 { out.insert(k); } } }
        x += 10_000;
    }
    out.into_iter().collect()
}
fn sd(x: i64, a: Point, b: Point) -> i64 { if x < a.x { a.x - x } else if x > b.x { x - b.x } else { 0 } }
fn show(c: &Case) -> String { format!("gap ±{} {}", c.g, c.strips.iter().map(|(p, w)| format!("w{w} {:?}", p.iter().map(|q| (q.x, q.y)).collect::<Vec<_>>())).collect::<Vec<_>>().join(" ; ")) }
#[test]
fn rv_current() {
    let n: u64 = std::env::var("RV_N").map(|s| s.parse().unwrap()).unwrap_or(4000);
    let r: Vec<_> = (0..n).into_par_iter().map(|s| { let c = case(s); let a = alone(&c); (s, run(&c, 100_000, false), a, c) }).collect();
    let (mut joined, mut must, mut bad) = (0, 0, vec![]);
    for (s, x, a, c) in &r { let Some((_, i)) = x else { continue }; joined += 1; for &k in a { must += 1; if (i[k] - 1.0).abs() > 1e-6 { bad.push((i[k], s, k, show(c))); } } }
    bad.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("CURRENT {n} layouts, {joined} joined, {must} tracks alone over a cut, {} not carrying it all; under 0.9: {}, 0.5: {}", bad.len(), bad.iter().filter(|b| b.0 < 0.9).count(), bad.iter().filter(|b| b.0 < 0.5).count());
    for b in bad.iter().take(4) { println!("   {b:?}"); }
    let one: Vec<_> = bad.iter().filter(|b| !b.3.contains(';')).collect(); println!("   with one track: {}", one.len()); for b in one.iter().take(4) { println!("   {b:?}"); }
}
#[test]
fn rv_drop() {
    let n: u64 = std::env::var("RV_M").map(|s| s.parse().unwrap()).unwrap_or(300);
    let r: Vec<_> = (0..n).into_par_iter().filter_map(|s| { let c = case(s); let t = run(&c, 25_000, true)?; Some((s, run(&c, 100_000, false).map(|x| x.0), t.0, show(&c))) }).collect();
    let mut q: Vec<(f64, u64, f64, f64, &str)> = r.iter().filter_map(|(s, x, t, c)| x.map(|x| (x / t, *s, x, *t, c.as_str()))).collect(); q.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at = |f: f64| q[((q.len() - 1) as f64 * f) as usize].0;
    println!("DROP {} joined in truth, {} not joined here; ratio to fine mesh: min {:.2} 5% {:.2} median {:.2} 95% {:.2} max {:.2}", r.len(), r.iter().filter(|x| x.1.is_none()).count(), at(0.0), at(0.05), at(0.5), at(0.95), at(1.0));
    for b in q.iter().take(3).chain(q.iter().rev().take(3)) { println!("   {b:?}"); }
}
/// A line a case for comparing builds: seed, joined, each track alone over a cut, and its current.
#[test]
fn rv_dump() {
    let n: u64 = std::env::var("RV_N").map(|s| s.parse().unwrap()).unwrap_or(4000);
    let r: Vec<String> = (0..n).into_par_iter().filter_map(|s| { let c = case(s); let a = alone(&c); let (_, i) = run(&c, 100_000, false)?;
        Some(a.iter().map(|&k| { let (p, w) = &c.strips[k]; let in_ = (c.g - p[0].x.max(-c.g)).min(p[p.len()-1].x.min(c.g) + c.g); format!("K {s} {k} {:.6} w{w} spans{in_} {}\n", i[k], show(&c)) }).collect::<String>()) }).collect();
    print!("{}", r.concat());
}
/// The most current through a section square across strip `k`, its centre between the pours, from a fine mesh of all the copper.
fn truth(c: &Case, h: i64) -> Option<Vec<f64>> {
    let mut parts: Vec<_> = pours(c.g).into_iter().map(|r| (Polarity::Positive, r)).collect();
    for (p, w) in &c.strips { for s in p.windows(2) { parts.push((Polarity::Positive, caps(s[0], s[1], *w))); } }
    let n = 3 * MM / h; let at = |x: i64| (0..n).map(move |k| Tap { at: Point::new(x, -3 * MM / 2 + k * h + h / 2), layer: 0 });
    let p = Problem { sheets: vec![Sheet { layer: 0, copper: merge_layer(&parts, &[]), g_square: G, origin: Some(Point::new(-3 * MM, -3 * MM)) }], strips: vec![], barrels: vec![],
        sources: at(-3 * MM + h / 2).map(|t| (t, 1.0)).collect(), loads: at(3 * MM - h / 2).map(|t| (t, 1.0 / n as f64)).collect(), cell_nm: h, reach_nm: 1, max_nodes: 4_000_000 };
    let s = solve(&p).ok()?; s.loads.iter().copied().collect::<Option<Vec<f64>>>()?; let m = &s.maps[0];
    let v = |x: f64, y: f64| -> Option<f64> { m.at(Point::new(x as i64, y as i64)) };
    let hf = h as f64;
    Some(c.strips.iter().map(|(p, w)| { let mut best = 0f64;
        for s in p.windows(2) { let (a, b) = (s[0], s[1]); let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64); let l = (dx * dx + dy * dy).sqrt(); if l < 1.0 { continue; } let (dx, dy) = (dx / l, dy / l);
            let steps = (l / hf).ceil() as i64;
            for k in 0..=steps { let t = l * k as f64 / steps as f64; let (x, y) = (a.x as f64 + t * dx, a.y as f64 + t * dy); if x.abs() >= c.g as f64 { continue; }
                let q = (*w as f64 / hf * 2.0) as i64; let du = *w as f64 / q as f64; let mut i = 0.0;
                for j in 0..q { let u = -(*w as f64) / 2.0 + (j as f64 + 0.5) * du; let (px, py) = (x - u * dy, y + u * dx);
                    let d = |ex: f64, ey: f64| match (v(px - ex, py - ey), v(px, py), v(px + ex, py + ey)) { (Some(a), Some(_), Some(b)) => (a - b) / (2.0 * hf), (None, Some(a), Some(b)) | (Some(a), Some(b), None) => (a - b) / (2.0 * hf), _ => 0.0 };
                    i += G * (d(hf, 0.0) * dx + d(0.0, hf) * dy) * du; }
                best = best.max(i.abs()); } }
        best }).collect())
}
#[test]
fn rv_section() {
    let seeds: Vec<u64> = std::env::var("RV_SEEDS").unwrap().split(',').map(|s| s.parse().unwrap()).collect();
    let r: Vec<String> = seeds.into_par_iter().filter_map(|s| { let c = case(s); let t = truth(&c, std::env::var("RV_H").map_or(25_000, |v| v.parse().unwrap()))?; let i = run(&c, 100_000, false).map(|x| x.1);
        Some((0..c.strips.len()).map(|k| format!("S {s} {k} {:.3} {} {}\n", t[k], i.as_ref().map_or("none".into(), |i| format!("{:.3}", i[k])), show(&c))).collect::<String>()) }).collect();
    print!("{}", r.concat());
}
#[test]
fn rv_bend() {
    for (g, w) in [(100_000i64, MM), (100_000, 1_600_000), (250_000, 1_600_000), (500_000, MM), (100_000, 500_000)] {
        let far = [Point::new(-g - MM, 0), Point::new(g + MM, 0)];
        let mut row = vec![];
        for extra in [None, Some(0), Some(g + 50_000), Some(g + 100_000), Some(g + 200_000), Some(g + 400_000)] {
            let mut p = vec![far[0]]; p.extend(extra.map(|x| Point::new(x, 0))); p.push(far[1]);
            let (d, i) = run(&Case { g, strips: vec![(p, w)] }, 100_000, false).unwrap(); row.push(format!("{}: {:.2} A drop {:.2}", extra.map_or("straight".into(), |x| format!("+pt {:.2}", x as f64 / 1e6)), i[0], d));
        }
        let t = run(&Case { g, strips: vec![(far.to_vec(), w)] }, 25_000, true).unwrap().0;
        println!("BEND gap {} w {} (1 A, fine-mesh drop {t:.2}): {}", 2 * g, w, row.join(" | "));
    }
}
#[test]
fn rv_single() { // one track of 2-4 points over the gap, both ends well in the pours
    let n: u64 = std::env::var("RV_N").map(|s| s.parse().unwrap()).unwrap_or(3000);
    let r: Vec<_> = (0..n).into_par_iter().filter_map(|s| { let mut r = Lcg::new(s + 7_000_000); let g = r.range(2, 15) * 50_000; let w = r.range(1, 20) * 100_000; let m = r.range(0, 2);
        let mut xs: Vec<i64> = (0..m).map(|_| r.range(-g - 800_000, g + 800_000)).collect(); xs.push(-g - MM); xs.push(g + MM); xs.sort();
        let p: Vec<_> = xs.into_iter().map(|x| Point::new(x, r.range(-300_000, 300_000))).collect(); let c = Case { g, strips: vec![(p, w)] };
        Some((run(&c, 100_000, false)?.1[0], m, 2 * g < w / 2, show(&c))) }).collect();
    for m in 0..3 { for nar in [false, true] { let q: Vec<_> = r.iter().filter(|x| x.1 == m && x.2 == nar).collect(); println!("SINGLE {m} points between, gap {} half the width: {} tracks, under 0.99 A: {}, under 0.7: {}, least {:.2}", if nar { "under" } else { "over" }, q.len(), q.iter().filter(|x| x.0 < 0.99).count(), q.iter().filter(|x| x.0 < 0.7).count(), q.iter().map(|x| x.0).fold(9.0, f64::min)); } }
}
