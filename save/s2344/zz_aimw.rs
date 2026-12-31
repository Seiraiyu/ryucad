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

// #2504's second look: a box's edge a few nm off a round solid, and one to three more tools about the places its cut ends.
struct T { b: Body, d: Box<dyn Fn(V) -> f64>, c: V, r: f64 }
fn boxed(k: u128, o: V, e: [V; 3], f: &Frame, w: V) -> Option<T> {
    let place = Rigid::translation(Vector3::new(o[0], o[1], o[2])).then_after(&Rigid::from_frame(f));
    let b = primitive::block(OpKey(k), w[0], w[1], w[2], &place).ok()?.0;
    let c = [0, 1, 2].map(|i| o[i] + (0..3).map(|j| e[j][i] * w[j] * 0.5).sum::<f64>());
    Some(T { b, c, r: 0.7 * (w[0].hypot(w[1]).hypot(w[2])), d: Box::new(move |p| { let q = [0, 1, 2].map(|k| p[k] - o[k]); (0..3).map(|j| { let l: f64 = (0..3).map(|k| e[j][k] * q[k]).sum(); (-l).max(l - w[j]) }).fold(f64::MIN, f64::max) }) })
}
#[test]
fn zz_aimw() {
    let env = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap());
    let (sh, of, n) = (env("SHARD", 0), env("OF", 4), env("N", 4000)); let t0 = std::time::Instant::now(); let secs = env("SECS", 1 << 30);
    let list: Option<Vec<u64>> = std::env::var("LIST").ok().map(|f| std::fs::read_to_string(f).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect());
    let log = std::env::var("LOOSE_LOG").ok(); let len = || log.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    let seeds: Vec<u64> = match &list { Some(l) => l.iter().copied().filter(|x| x % of == sh).collect(), None => (sh..n).step_by(of as usize).collect() };
    for i in seeds {
        if t0.elapsed().as_secs() >= secs { println!("CUT {i}"); break; }
        let mut q = R(i * 6007 + 101); let r = q.l(0.002, 0.05); let h = q.u(1.0, 3.0) * r;
        let s = match q.k(8) { 0 | 1 | 2 => S::Sphere(r), 3 | 4 => S::Cyl(r, h), 5 => S::Cone(r, h), 6 => S::Fru(r, r * 0.5, h), _ => S::Tor(r, r * 0.3) };
        let (p, nn, tt) = s.at(q.u(0.0, 6.28), q.u(0.1, 0.9)); let bb = cross(nn, tt);
        let a = [0.0, std::f64::consts::FRAC_PI_2, q.u(0.0, 3.1)][q.k(3)]; let along = mix(tt, a.cos(), bb, a.sin()); let side = cross(nn, along);
        // the edge's two faces slope into the solid, so the box is cut along an arc and not only touched
        let g = q.u(1.7, 4.5); let x = mix(nn, g.cos(), side, g.sin()); let Some(fr) = frame(along, x) else { continue };
        let w = [q.l(0.05, 0.8) * r, q.l(0.05, 0.8) * r, q.l(0.05, 0.8) * r];
        let off = q.l(2e-9, 1.2e-7) * if q.k(5) == 0 { -1.0 } else { 1.0 }; let back = [0.5, 0.0, q.n()][q.k(3)] * w[2];
        let o = [0, 1, 2].map(|k| p[k] + nn[k] * off - fr.0[2][k] * back);
        let Some(graze) = boxed(2, o, fr.0, &fr.1, w) else { continue }; let mut tools = vec![graze];
        for t in 0..1 + q.k(3) {
            // about the graze, an end of the edge, or somewhere on the box
            let c: V = match q.k(5) { 0 | 1 => p, 2 => o, 3 => [0, 1, 2].map(|k| o[k] + fr.0[2][k] * w[2]), _ => { let f = [q.n(), q.n(), q.n()]; [0, 1, 2].map(|k| o[k] + (0..3).map(|j| fr.0[j][k] * w[j] * f[j]).sum::<f64>()) } };
            let size = q.l(0.02, 1.0) * r; let c = [0, 1, 2].map(|k| c[k] + q.u(-0.9, 0.9) * size); let key = 20 + t as u128;
            let made = if q.k(2) == 0 { let b = primitive::sphere(OpKey(key), size, &Rigid::translation(Vector3::new(c[0], c[1], c[2]))); b.ok().map(|b| T { b: b.0, c, r: size, d: Box::new(move |p| (p[0] - c[0]).hypot(p[1] - c[1]).hypot(p[2] - c[2]) - size) }) }
            else { let v = [q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)]; let u = [q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)]; frame(v, u).and_then(|(e, f)| { let w = [q.u(0.5, 2.0) * size, q.u(0.5, 2.0) * size, q.u(0.5, 2.0) * size]; let o = [0, 1, 2].map(|k| c[k] - (0..3).map(|j| e[j][k] * w[j] * 0.5).sum::<f64>()); boxed(key, o, e, &f, w) }) };
            if let Some(m) = made { tools.push(m); }
        }
        if let Ok(k) = std::env::var("KEEP") { let k: Vec<usize> = k.split(',').map(|x| x.parse().unwrap()).collect(); let mut j = 0; tools.retain(|_| { j += 1; k.contains(&(j - 1)) }); }
        println!("LAY {i} {s:?} contact {p:?} n {nn:?} off {off:.3e} box o {o:?} e {:?} w {w:?}", fr.0); for t in &tools { println!("  tool c {:?} r {:e} faces {} at contact {:.3e}", t.c, t.r, t.b.faces().count(), (t.d)(p)); }
        let a = s.body(); let ts: Vec<Tool> = tools.iter().enumerate().map(|(j, t)| Tool { key: ToolKey(j as u128 + 1), body: &t.b, place: Rigid::IDENTITY }).collect(); let mut out = String::new();
        for (name, op) in [("S", BooleanOp::Subtract), ("I", BooleanOp::Intersect), ("U", BooleanOp::Unite)] {
            let before = len(); let got = boolean(OpKey(9), op, &a, &ts);
            if len() > before { use std::io::Write; let _ = std::fs::OpenOptions::new().append(true).open(log.as_ref().unwrap()).and_then(|mut f| f.write_all(format!("#{i} {name}\n").as_bytes())); }
            let c = match got { Err(e) => { let e = format!("{e:?}").replace("InvalidBoolean(", ""); out += &format!(" {name}:{}", e.split(|c: char| !c.is_alphanumeric()).next().unwrap()); continue; } Ok((c, _)) => c };
            out += &format!(" {name}:OK f{} h{:x}", c.faces().count(), format!("{c:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)));
            if list.is_none() { continue; }
            let chord = r * 2e-4; let Ok(mesh) = ryukei::mesh::tessellate(&c, &ryukei::mesh::MeshParams::new(chord, 0.5)) else { println!("PT {i} {name} NOMESH"); continue }; let (mut mb, mut mg, mut mn) = (0, 0, 0); let wind = |x: V| -> f64 { mesh.welded_triangles().map(|t| { let [a, b, c] = t.map(|i| { let q = mesh.positions[i as usize]; [q.x - x[0], q.y - x[1], q.z - x[2]] }); let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; let l = |a: V| dot(a, a).sqrt(); let (la, lb, lc) = (l(a), l(b), l(c)); let num = dot(a, cross(b, c)); let den = la * lb * lc + dot(a, b) * lc + dot(b, c) * la + dot(c, a) * lb; 2.0 * num.atan2(den) }).sum::<f64>() / (4.0 * std::f64::consts::PI) };
            println!("  {name} volume {:.9e} mesh tris {} faults {} selfx {:?}", vol(&c), mesh.triangles.len(), mesh.faults.len(), check::check_intersections(&c));
            let mut g = R(i + 5); let (mut good, mut wrong, mut unsure, mut deep) = (0, 0, 0, (0.0, String::new()));
            for t in 0..(env("PTS", 6000)) {
                let c3 = [g.u(-1.0, 1.0), g.u(-1.0, 1.0), g.u(-1.0, 1.0)];
                let x: V = match t % 4 { 0 => { let z = g.l(1e-7, 0.3) * r; [0, 1, 2].map(|k| p[k] + c3[k] * z) } 1 | 2 => { let m = &tools[g.k(tools.len())]; [0, 1, 2].map(|k| m.c[k] + c3[k] * m.r) } _ => [c3[0] * 1.4 * r, c3[1] * 1.4 * r, c3[2] * 1.4 * r + if matches!(s, S::Cyl(..) | S::Cone(..) | S::Fru(..)) { h / 2.0 } else { 0.0 }] };
                let ds = s.d(x); let dt: Vec<f64> = tools.iter().map(|m| (m.d)(x)).collect(); let near = dt.iter().fold(ds.abs(), |m, d| m.min(d.abs())); if near < 2e-7 { continue; }
                let (is, any) = (ds < 0.0, dt.iter().any(|&d| d < 0.0)); let should = match op { BooleanOp::Intersect => is && any, BooleanOp::Subtract => is && !any, BooleanOp::Unite => is || any };
                let inside = if c.faces().next().is_none() { Some(false) } else { match ryukei::intersect::point_in_body(&c, Point3::new(x[0], x[1], x[2])) { Ok(ryukei::intersect::Inclusion::Inside) => Some(true), Ok(ryukei::intersect::Inclusion::Outside) => Some(false), _ => None } };
                match inside { None => unsure += 1, Some(y) if y == should => { good += 1; if good % 60 == 0 && near > 3.0 * chord && (wind(x) > 0.5) != should { mb += 1; println!("  MESH-WRONG at a good point {x:?} wind {:.3}", wind(x)); } } Some(y) => { wrong += 1; let v = wind(x); if near < 3.0 * chord { /* too near for this mesh */ mn += 1; } else if (v > 0.5) == should { mg += 1; } else { mb += 1; } println!("  Q {name} {x:?} point_in_body {y} should {should} mesh winding {v:.4}"); if std::env::var("SHOW").is_ok() { println!("  W {name} {x:?} body {y} round {ds:.2e} tools {dt:.2?}"); } if near > deep.0 { deep = (near, format!("{x:?} body {y} should {should}")); } } }
            }
            let sum = vol(&c); println!("MESH {i} {name}: vol {sum:.10e} meshfaults {} agrees with the formulas at {mg}, against at {mb}, too near {mn}", mesh.faults.len()); println!("PT {i} {name} good {good} wrong {wrong} unsure {unsure} faults {} deepest {:.2e} {}", check::check(&c).len(), deep.0, deep.1);
        }
        println!("AIM{i} {s:?} tools {} off {off:.2e}{out}", tools.len());
    }
}
