// what each operation must hold, worked out from the shapes' own formulas, against the finished bodies: points a set distance off every surface, most of them where two surfaces run close
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{check, primitive};
use std::f64::consts::{FRAC_PI_2, TAU};
type P = [f64; 3];
#[derive(Clone, Copy)]
enum S { Tor(P, f64, f64), Cyl(P, f64, f64), Sph(P, f64), Cone(f64, f64), Block(P, f64, P) }
fn mv(p: P, c: P) -> P { [p[0] - c[0], p[1] - c[1], p[2] - c[2]] }
impl S {
    fn d(self, p: P) -> f64 { match self {
        S::Tor(c, a, b) => { let q = mv(p, c); (q[0].hypot(q[1]) - a).hypot(q[2]) - b }
        S::Cyl(c, r, h) => { let q = mv(p, c); (q[0].hypot(q[1]) - r).max(-q[2]).max(q[2] - h) }
        S::Sph(c, r) => { let q = mv(p, c); (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt() - r }
        S::Cone(r, h) => ((p[0].hypot(p[1]) - r * (1.0 - p[2] / h)) * h / r.hypot(h)).max(-p[2]),
        S::Block(c, t, w) => { let q = mv(p, c); let (s, k) = t.sin_cos(); let u = [q[0], q[2], -q[1]]; let l = [u[0] * k + u[1] * s, u[1] * k - u[0] * s, u[2]]; (0..3).map(|i| (-l[i]).max(l[i] - w[i])).fold(f64::MIN, f64::max) }
    } }
    // a point of its surface and the outward normal
    fn at(self, q: &mut impl FnMut() -> f64) -> (P, P) { let (a, b, c) = (q(), q(), q()); let (s, k) = (a * TAU).sin_cos(); match self {
        S::Tor(o, r, m) => { let (v, u) = (b * TAU).sin_cos(); let n = [k * u, s * u, v]; ([o[0] + k * (r + m * u), o[1] + s * (r + m * u), o[2] + m * v], n) }
        S::Cyl(o, r, h) => if c < 0.6 { ([o[0] + r * k, o[1] + r * s, o[2] + h * b], [k, s, 0.0]) } else { let x = r * b.sqrt(); let up = c > 0.8; ([o[0] + x * k, o[1] + x * s, o[2] + if up { h } else { 0.0 }], [0.0, 0.0, if up { 1.0 } else { -1.0 }]) },
        S::Sph(o, r) => { let z = 2.0 * b - 1.0; let w = (1.0 - z * z).sqrt(); let n = [w * k, w * s, z]; ([o[0] + r * n[0], o[1] + r * n[1], o[2] + r * n[2]], n) }
        S::Cone(r, h) => { let x = b.sqrt(); if c < 0.6 { let l = r.hypot(h); ([r * x * k, r * x * s, h * (1.0 - x)], [k * h / l, s * h / l, r / l]) } else { ([r * x * k, r * x * s, 0.0], [0.0, 0.0, -1.0]) } }
        S::Block(o, t, w) => { let f = (c * 6.0) as usize; let i = f / 2; let hi = f % 2; let mut l = [a * w[0], b * w[1], q() * w[2]]; l[i] = if hi == 1 { w[i] } else { 0.0 }; let mut m = [0.0; 3]; m[i] = if hi == 1 { 1.0 } else { -1.0 };
            let (s, k) = t.sin_cos(); let g = |l: P| { let u = [l[0] * k - l[1] * s, l[0] * s + l[1] * k, l[2]]; [u[0], -u[2], u[1]] }; let (p, n) = (g(l), g(m)); ([p[0] + o[0], p[1] + o[1], p[2] + o[2]], n) }
    } }
}
#[test]
fn rvscan() {
    let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z)); let i = Rigid::IDENTITY; let a30 = match std::env::var("ANG").as_deref() { Ok("1") => std::f64::consts::FRAC_PI_6, Ok("2") => FRAC_PI_2 / 3.0, Ok("3") => 0.5236, _ => 30.0 * std::f64::consts::PI / 180.0 }; println!("RV angle {a30:?}"); let turn = Rigid::rotation(UnitVector3::Z, a30);
    let b1 = (1.1518837245496098e-5, 0.009062500000000001, -0.0004999194566227684); let w = [0.0034375, 0.0035000000000000005, 0.008125];
    let one: (&str, Vec<Body>, Vec<S>) = ("11094", vec![primitive::torus(OpKey(1), 0.02, 0.005, &i).unwrap().0, primitive::cylinder(OpKey(10), 0.035, 0.010000000000000002, &t(-0.00625, -0.01875, -0.005000000000000001)).unwrap().0, primitive::sphere(OpKey(11), 0.020000000000000004, &t(-0.00625, -0.00625, 0.0).then_after(&turn)).unwrap().0],
        vec![S::Tor([0.0; 3], 0.02, 0.005), S::Cyl([-0.00625, -0.01875, -0.005000000000000001], 0.035, 0.010000000000000002), S::Sph([-0.00625, -0.00625, 0.0], 0.020000000000000004)]);
    let two: (&str, Vec<Body>, Vec<S>) = ("59390", vec![primitive::cone(OpKey(1), 0.005, 0.0025, &i).unwrap().0, primitive::block(OpKey(10), w[0], w[1], w[2], &t(b1.0, b1.1, b1.2).then_after(&Rigid::rotation(UnitVector3::X, FRAC_PI_2).then_after(&turn))).unwrap().0, primitive::torus(OpKey(11), 0.0025, 0.000625, &t(-0.001875, 0.000625, 0.000625).then_after(&turn)).unwrap().0],
        vec![S::Cone(0.005, 0.0025), S::Block([b1.0, b1.1, b1.2], a30, w), S::Tor([-0.001875, 0.000625, 0.000625], 0.0025, 0.000625)]);
    let mut bad_formula = 0;
    for (name, bodies, f) in [one, two] {
        let tl: Vec<Tool> = bodies[1..].iter().enumerate().map(|(j, b)| Tool { key: ToolKey(j as u128 + 1), body: b, place: i }).collect();
        let out: Vec<(&str, Option<Body>)> = [("subtract", BooleanOp::Subtract), ("intersect", BooleanOp::Intersect), ("unite", BooleanOp::Unite)].into_iter().map(|(n, o)| match boolean(OpKey(9), o, &bodies[0], &tl) { Ok((c, _)) => { println!("RV {name} {n} ok faces {} check {}", c.faces().count(), check::check(&c).len()); (n, Some(c)) } Err(e) => { println!("RV {name} {n} ERR {}", format!("{e:?}").chars().take(40).collect::<String>()); (n, None) } }).collect();
        let (bodies, f, out) = (&bodies, &f, &out);
        let got: Vec<_> = std::thread::scope(|s| { let hs: Vec<_> = (0..5u64).map(|th| s.spawn(move || {
            let mut z = th * 7919 + 13; let mut q = move || { z = z.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut x = z; x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((x ^ (x >> 31)) >> 11) as f64 / (1u64 << 53) as f64 };
            let t0 = std::time::Instant::now(); let (mut n, mut close, mut unsure, mut form) = (0, 0, 0, 0); let mut wrong: Vec<(usize, f64, P)> = vec![];
            while t0.elapsed().as_secs() < std::env::var("SECS").map_or(14, |x| x.parse().unwrap()) {
                let k = (q() * 3.0) as usize; let (p, m) = f[k].at(&mut q); let near = (0..3).filter(|&j| j != k).any(|j| f[j].d(p).abs() < 3e-5); if !near && q() > 0.02 { continue; }
                let off = [2e-7, 1e-6, 5e-6][(q() * 3.0) as usize] * if q() < 0.5 { 1.0 } else { -1.0 }; let p = [p[0] + m[0] * off, p[1] + m[1] * off, p[2] + m[2] * off]; let d = [f[0].d(p), f[1].d(p), f[2].d(p)]; let gap = d.iter().fold(1.0f64, |a, x| a.min(x.abs())); if gap < 1.5e-7 { continue; }
                n += 1; close += near as usize; let pt = Point3::new(p[0], p[1], p[2]); let tool = d[1] < 0.0 || d[2] < 0.0; let want = [d[0] < 0.0 && !tool, d[0] < 0.0 && tool, d[0] < 0.0 || tool];
                if n % 50 == 0 { for j in 0..3 { if let Ok(x) = point_in_body(&bodies[j], pt) { if (x == Inclusion::Inside) != (d[j] < 0.0) { form += 1; } } } }
                for (j, (_, c)) in out.iter().enumerate() { if let Some(c) = c { match point_in_body(c, pt) { Ok(x) => if (x == Inclusion::Inside) != want[j] { wrong.push((j, gap, p)); }, Err(_) => unsure += 1 } } }
            } (n, close, unsure, form, wrong) })).collect(); hs.into_iter().map(|h| h.join().unwrap()).collect() });
        let mut all: Vec<_> = got.iter().flat_map(|g| g.4.clone()).collect(); all.sort_by(|a, b| b.1.total_cmp(&a.1)); bad_formula += got.iter().map(|g| g.3).sum::<usize>();
        println!("RV {name} points {} close {} unsure {} formula-against-inputs {}", got.iter().map(|g| g.0).sum::<usize>(), got.iter().map(|g| g.1).sum::<usize>(), got.iter().map(|g| g.2).sum::<usize>(), bad_formula);
        for j in 0..3 { let w: Vec<_> = all.iter().filter(|x| x.0 == j).collect(); let steady = w.iter().take(60).filter(|x| { let c = out[j].1.as_ref().unwrap(); let bad = (0..9).filter(|s| { let e = |a: i32| f64::from(a - 1) * 3.1e-8; let p = [x.2[0] + e(s % 3), x.2[1] + e(s / 3), x.2[2] + e((s * 2) % 3)]; let d = [f[0].d(p), f[1].d(p), f[2].d(p)]; let tool = d[1] < 0.0 || d[2] < 0.0; let want = [d[0] < 0.0 && !tool, d[0] < 0.0 && tool, d[0] < 0.0 || tool]; point_in_body(c, Point3::new(p[0], p[1], p[2])).is_ok_and(|x| (x == Inclusion::Inside) != want[j]) }).count(); bad >= 5 }).count(); println!("RV {name} {} wrong {} (steady under a 30 nm nudge: {steady} of {}) {}", out[j].0, w.len(), w.len().min(60), w.iter().take(3).map(|x| format!("[{:.2e} at {:?}]", x.1, x.2)).collect::<String>()); }
    }
}
