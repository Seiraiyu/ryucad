use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::measure::{Entity, Properties, properties};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{check, primitive};
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } match properties(b, Entity::Body) { Ok(Properties::Body { volume, .. }) => volume.value(), _ => f64::NAN } }
struct R(u64);
impl R {
    fn n(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }
    fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n() }
    fn l(&mut self, a: f64, b: f64) -> f64 { (a.ln() + (b.ln() - a.ln()) * self.n()).exp() }
    fn k(&mut self, n: usize) -> usize { ((self.n() * n as f64) as usize).min(n - 1) }
}
type V = [f64; 3];
#[derive(Clone, Copy, Debug)]
enum S { Sphere(f64), Cyl(f64, f64), Cone(f64, f64), Fru(f64, f64, f64), Tor(f64, f64) }
impl S {
    fn d(self, p: V) -> f64 { let q = p[0].hypot(p[1]); match self {
        S::Sphere(r) => q.hypot(p[2]) - r, S::Tor(a, b) => (q - a).hypot(p[2]) - b,
        S::Cyl(r, h) => (q - r).max(-p[2]).max(p[2] - h),
        S::Cone(r, h) => { let l = r.hypot(h); (((q - r) * h + p[2] * r) / l).max(-p[2]) }
        S::Fru(a, b, h) => { let l = (a - b).hypot(h); (((q - a) * h + p[2] * (a - b)) / l).max(-p[2]).max(p[2] - h) } } }
    fn vol(self) -> f64 { let pi = std::f64::consts::PI; match self { S::Sphere(r) => 4.0 / 3.0 * pi * r * r * r, S::Cyl(r, h) => pi * r * r * h, S::Cone(r, h) => pi * r * r * h / 3.0, S::Fru(a, b, h) => pi * h * (a * a + a * b + b * b) / 3.0, S::Tor(a, b) => 2.0 * pi * pi * a * b * b } }
    fn body(self) -> Body { let i = Rigid::IDENTITY; let k = OpKey(1); match self { S::Sphere(r) => primitive::sphere(k, r, &i), S::Cyl(r, h) => primitive::cylinder(k, r, h, &i), S::Cone(r, h) => primitive::cone(k, r, h, &i), S::Fru(a, b, h) => primitive::frustum(k, a, b, h, &i), S::Tor(a, b) => primitive::torus(k, a, b, &i) }.unwrap().0 }
    // a point of the curved side, its outward normal and two tangents
    fn at(self, t: f64, u: f64) -> (V, V, V) { let (s, c) = t.sin_cos(); let ring = [-s, c, 0.0]; match self {
        S::Sphere(r) => { let z = 2.0 * u - 1.0; let q = (1.0 - z * z).max(0.0).sqrt(); let n = [q * c, q * s, z]; ([n[0] * r, n[1] * r, n[2] * r], n, ring) }
        S::Cyl(r, h) => ([r * c, r * s, u * h], [c, s, 0.0], ring),
        S::Cone(r, h) => { let l = r.hypot(h); let q = r * (1.0 - u); ([q * c, q * s, u * h], [c * h / l, s * h / l, r / l], ring) }
        S::Fru(a, b, h) => { let l = (a - b).hypot(h); let q = a + (b - a) * u; ([q * c, q * s, u * h], [c * h / l, s * h / l, (a - b) / l], ring) }
        S::Tor(a, b) => { let (v, w) = (std::f64::consts::TAU * u).sin_cos(); let q = a + b * w; ([q * c, q * s, b * v], [w * c, w * s, v], ring) } } }
}
fn cross(a: V, b: V) -> V { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn mix(a: V, x: f64, b: V, y: f64) -> V { [a[0] * x + b[0] * y, a[1] * x + b[1] * y, a[2] * x + b[2] * y] }
// the shared volume, by halving the box's cells the surface may pass through; and how far off it may be
fn shared(s: S, o: V, e: [V; 3], w: V) -> (f64, f64) {
    let mut cells = vec![[0.5f64, 0.5, 0.5]]; let mut h = 0.5f64; let vb = w[0] * w[1] * w[2]; let mut v = 0.0;
    loop {
        let rad = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt() * h; let cv = vb * (2.0 * h).powi(3); let mut left = vec![];
        for c in &cells { let p = [0, 1, 2].map(|i| o[i] + (0..3).map(|j| e[j][i] * w[j] * c[j]).sum::<f64>()); let d = s.d(p); if d > rad { } else if d < -rad { v += cv } else { left.push((*c, d)) } }
        if left.len() > 12000 || h < 1e-9 || left.is_empty() { let near: f64 = left.iter().map(|(_, d)| cv * (0.5 - d / rad).clamp(0.0, 1.0)).sum(); return (v + near, left.len() as f64 * cv * 0.05); }
        h /= 2.0; cells = left.iter().flat_map(|(c, _)| (0..8).map(move |k| [0, 1, 2].map(|i| c[i] + if k >> i & 1 == 1 { h } else { -h }))).collect();
    }
}
fn frame(z: V, x: V) -> Option<([V; 3], Frame)> { let f = Frame::new(Point3::ORIGIN, Vector3::new(z[0], z[1], z[2]), Vector3::new(x[0], x[1], x[2])).ok()?; let m = Rigid::from_frame(&f).rotation_matrix(); Some(([0, 1, 2].map(|j| [m[0][j], m[1][j], m[2][j]]), f)) }
#[test]
fn zz_rv2504() {
    let env = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap()); let (sh, of, n, secs) = (env("SHARD", 0), env("OF", 4), env("N", 4000), env("SECS", 55));
    let fam = std::env::var("FAM").unwrap(); let kind = std::env::var("KIND").unwrap(); let t0 = std::time::Instant::now();
    let only: Option<std::collections::HashSet<u64>> = std::env::var("ONLY").ok().map(|f| std::fs::read_to_string(f).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect()); let weigh = env("VOL", 0) == 1;
    for i in (sh..n).step_by(of as usize) {
        if t0.elapsed().as_secs() >= secs { println!("CUT {i}"); break; }
        if only.as_ref().is_some_and(|o| !o.contains(&i)) { continue; }
        let mut q = R(i * 7919 + 13); let half = |q: &mut R, a: f64, b: f64| (q.u(a, b) * 2000.0).round() / 2000.0;
        let r = if q.k(2) == 0 { half(&mut q, 0.002, 0.05) } else { q.l(0.001, 0.08) }; let h = half(&mut q, 0.5 * r + 0.001, 3.0 * r + 0.002);
        let s = match kind.as_str() { "sphere" => S::Sphere(r), "cyl" => S::Cyl(r, h), "cone" => S::Cone(r, h), "fru" => S::Fru(r, r * 0.5, h), _ => S::Tor(r, (r * [0.2, 0.25, 0.4][q.k(3)]).max(0.0005)) };
        let (o, e, f, w, tag): (V, [V; 3], Frame, V, String);
        match fam.as_str() {
            // round sizes on a half-millimetre grid, square to the axes: flush faces, tangents, corners on the surface
            "grid" => { w = [half(&mut q, 0.001, 2.0 * r), half(&mut q, 0.001, 2.0 * r), half(&mut q, 0.001, 2.0 * r)]; o = [half(&mut q, -r - w[0], r), half(&mut q, -r - w[1], r), half(&mut q, -r - w[2], r + h)]; let g = frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).unwrap(); e = g.0; f = g.1; tag = "g".into(); }
            // any turn and place, everyday sizes
            "any" => { let mut d = || [q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)]; let Some(g) = frame(d(), d()) else { continue }; e = g.0; f = g.1; w = [q.l(0.1, 2.5) * r, q.l(0.1, 2.5) * r, q.l(0.1, 2.5) * r]; let (p, _, _) = s.at(q.u(0.0, 6.28), q.n()); let c = [q.n(), q.n(), q.n()]; o = [0, 1, 2].map(|k| p[k] - (0..3).map(|j| e[j][k] * w[j] * c[j]).sum::<f64>()); tag = "a".into(); }
            // a box's edge lying along the surface, a little off it, its corner somewhere near the touch
            _ => {
                let (p, nn, tt) = s.at(if q.k(2) == 0 { q.k(8) as f64 * std::f64::consts::FRAC_PI_4 } else { q.u(0.0, 6.28) }, if q.k(3) == 0 { 0.5 } else { q.u(0.05, 0.95) });
                let bb = cross(nn, tt); let a = [0.0, std::f64::consts::FRAC_PI_2, q.u(0.0, 3.1)][q.k(3)]; let along = mix(tt, a.cos(), bb, a.sin()); let side = cross(nn, along);
                let g = [0.0, 1.5707963267948966, -1.5707963267948966, 3.141592653589793, q.u(-3.1, 3.1)][q.k(5)] + if q.k(2) == 0 { 0.0 } else { q.u(-0.5, 0.5) }; let x = mix(nn, g.cos(), side, g.sin()); let Some(fr) = frame(along, x) else { continue }; e = fr.0; f = fr.1;
                w = [q.l(0.02, 1.2) * r, q.l(0.02, 1.2) * r, q.l(0.05, 1.5) * r]; let off = if q.k(8) == 0 { 0.0 } else { q.l(1e-9, 1e-3) * if q.k(2) == 0 { 1.0 } else { -1.0 } };
                let back = [0.0, 0.5 * w[2], q.u(0.0, 1.0) * w[2], q.l(1e-8, 1e-3)][q.k(4)]; o = [0, 1, 2].map(|k| p[k] + nn[k] * off - e[2][k] * back); tag = format!("off {off:.2e} back {back:.2e}"); }
        }
        let place = Rigid::translation(Vector3::new(o[0], o[1], o[2])).then_after(&Rigid::from_frame(&f));
        let a = s.body(); let Ok((b, _)) = primitive::block(OpKey(2), w[0], w[1], w[2], &place) else { continue };
        let (want, off) = if weigh { shared(s, o, e, w) } else { (0.0, 0.0) }; let vb = w[0] * w[1] * w[2]; let tol = off + 1e-9 * (vb + s.vol()) + 2e-3 * want; let mut out = String::new(); let mut last = [f64::NAN; 3];
        for (m, (name, k, to)) in [("int", BooleanOp::Intersect, want), ("sub", BooleanOp::Subtract, s.vol() - want), ("uni", BooleanOp::Unite, s.vol() + vb - want)].into_iter().enumerate() {
            match boolean(OpKey(9), k, &a, &[Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY }]) {
                Err(x) => out += &format!(" | {name} ERR {}", format!("{x:?}").replace("InvalidBoolean(", "").chars().take(34).collect::<String>().replace(' ', "")),
                Ok((c, _)) if !weigh => { let (mut n, mut h) = (0, 0u64); for v in c.vertices() { n += 1; let p = c.vertex(v).unwrap().point; for x in [p.x, p.y, p.z] { h = (h ^ x.to_bits()).wrapping_mul(0x100_0000_01b3); } } out += &format!(" | {name} ok f{} e{} v{n} h{h:016x}", c.faces().count(), c.edges().count()); }
                Ok((c, _)) => {
                    // Exact points: seeded over the box, a little past it, and over the round body.
                    let mut g = R(i + 77); let (mut good, mut wrong, mut unsure, mut ex) = (0, 0, 0, String::new());
                    for t in 0..4000 {
                        let p: V = if t % 2 == 0 { let c = [g.u(-0.2, 1.2), g.u(-0.2, 1.2), g.u(-0.2, 1.2)]; [0, 1, 2].map(|k| o[k] + (0..3).map(|j| e[j][k] * w[j] * c[j]).sum::<f64>()) } else { let (sp, nn, _) = s.at(g.u(0.0, 6.28), g.n()); let d = g.u(-0.9, 0.1) * match s { S::Tor(_, b) => b, _ => r }; [0, 1, 2].map(|k| sp[k] + nn[k] * d) };
                        let rel = [0, 1, 2].map(|k| p[k] - o[k]); let l: V = [0, 1, 2].map(|j| (0..3).map(|k| e[j][k] * rel[k]).sum::<f64>());
                        let db = (0..3).map(|j| (-l[j]).max(l[j] - w[j])).fold(f64::MIN, f64::max); let ds = s.d(p);
                        if db.abs() < 1e-6 || ds.abs() < 1e-6 { continue; }
                        let (ib, is) = (db < 0.0, ds < 0.0); let should = match k { BooleanOp::Intersect => ib && is, BooleanOp::Subtract => is && !ib, BooleanOp::Unite => is || ib };
                        let inside = if c.faces().next().is_none() { Some(false) } else { match ryukei::intersect::point_in_body(&c, Point3::new(p[0], p[1], p[2])) { Ok(x) => { let x = format!("{x:?}"); if x.starts_with("Inside") { Some(true) } else if x.starts_with("Outside") { Some(false) } else { None } } Err(_) => None } };
                        match inside { None => unsure += 1, Some(x) if x == should => good += 1, Some(x) => { wrong += 1; if ex.is_empty() { ex = format!("{p:?} body {x} should {should} box {db:.3e} round {ds:.3e}"); } } }
                    }
                    println!("PT {kind} {i} {name} good {good} wrong {wrong} unsure {unsure} first {ex}");
                    let v = vol(&c); last[m] = v; let bad = !((v - to).abs() <= tol); out += &format!(" | {name} {} v{v:?} d{:+.1e} f{} c{}", if bad { "WRONG" } else { "ok" }, (v - to) / vb, c.faces().count(), check::check(&c).len()); }
            }
        }
        println!("RV {fam} {kind} {i}{out} ## {s:?} box {w:?} {tag} want {want:.4e} tol {tol:.1e}");
    }
}