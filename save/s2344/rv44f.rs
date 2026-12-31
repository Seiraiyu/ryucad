use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::measure::{Entity, Properties, properties};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{check, math, primitive};
fn vol(b: &Body) -> f64 { if b.faces().count() == 0 { return 0.0; } match properties(b, Entity::Body) { Ok(Properties::Body { volume, .. }) => volume.value(), Ok(_) => f64::NAN, Err(e) => { println!("    no volume: {e:?}"); f64::NAN } } }
struct R(u64);
impl R { fn n(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }
  fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n() } fn l(&mut self, a: f64, b: f64) -> f64 { (self.u(a.ln(), b.ln())).exp() } fn k(&mut self, n: usize) -> usize { (self.n() * n as f64) as usize } }
// length of the box's lines inside the solid cone (base z=0, radius r, height h), analytic roots
fn shared(r: f64, h: f64, [w, d, l]: [f64; 3], g: &Frame) -> f64 {
    #[allow(non_snake_case)] let N: usize = std::env::var("GRID").map_or(120, |x| x.parse().unwrap()); let (o, x, y, z) = (g.origin(), g.x().get(), g.y().get(), g.z().get()); let k = r / h; let mut s = 0.0;
    let ins = |p: Point3| p.z >= 0.0 && p.z <= h && p.x.hypot(p.y) <= k * (h - p.z);
    for i in 0..N { for j in 0..N { let p = o + x * (w * (i as f64 + 0.5) / N as f64) + y * (d * (j as f64 + 0.5) / N as f64);
        let mut c = vec![0.0, l]; if z.z.abs() > 1e-12 { c.push(-p.z / z.z); c.push((h - p.z) / z.z); }
        let q = h - p.z; let (a, b, e) = (z.x * z.x + z.y * z.y - k * k * z.z * z.z, p.x * z.x + p.y * z.y + k * k * q * z.z, p.x * p.x + p.y * p.y - k * k * q * q);
        let dd = b * b - a * e; if dd > 0.0 { let t = -(b + b.signum() * dd.sqrt()); if a != 0.0 { c.push(t / a); } if t != 0.0 { c.push(e / t); } }
        c.retain(|t| *t >= 0.0 && *t <= l); c.sort_by(f64::total_cmp);
        for v in c.windows(2) { if ins(p + z * ((v[0] + v[1]) / 2.0)) { s += v[1] - v[0]; } } } }
    s * w * d / (N * N) as f64 }
fn h(b: &Body) -> String { use std::hash::{Hash, Hasher}; let mut h = std::collections::hash_map::DefaultHasher::new(); ryukei::codec::encode_body(b).hash(&mut h); format!("{:016x}", h.finish()) }
fn fine(b: &Body) -> String { let mut o = String::new(); for ch in [1e-4, 1e-5] { let m = ryukei::measure::mass(b, 1.0, &ryukei::measure::MassOptions { chord: Some(ch), ..Default::default() }); o += &match m { Ok(m) => format!(" {:.12e}+-{:.0e}", m.volume.value(), m.volume.bound()), Err(e) => format!(" {e:?}").chars().take(60).collect() }; } o }
fn op(o: BooleanOp, a: &Body, b: &Body) -> Result<Body, String> { boolean(OpKey(9), o, a, &[Tool { key: ToolKey(1), body: b, place: Rigid::IDENTITY }]).map(|x| x.0).map_err(|e| format!("{e:?}").trim_start_matches("InvalidBoolean(").chars().take(11).collect()) }
// a flat face whose own outline crosses itself: every straight edge against every other edge of the face, by signed distance
fn selfx(b: &Body) -> Option<f64> {
    use ryukei::geom::{Curve, Surface}; let mut worst: Option<f64> = None;
    for f in b.faces() { let Surface::Plane(pl) = b.surface(b.face(f).unwrap().surface).unwrap() else { continue }; let nz = pl.frame().z().get();
        let es: Vec<_> = b.face_loops(f).flat_map(|l| b.loop_fins(l).collect::<Vec<_>>()).map(|x| b.fin(x).unwrap().edge).collect();
        for &li in &es { let le = b.edge(li).unwrap(); if !matches!(b.curve(le.curve).unwrap(), Curve::Line(_)) { continue; }
            let (p, q) = (b.vertex(le.start).unwrap().point, b.vertex(le.end).unwrap().point); let v = q - p; let len = v.dot(v).sqrt(); let dir = v * (1.0 / len); let side = nz.cross(dir);
            for &oi in &es { if oi == li { continue; } let oe = b.edge(oi).unwrap(); let c = b.curve(oe.curve).unwrap(); let [t0, t1] = oe.interval;
                let d = |t: f64| (c.point(t) - p).dot(side); let mut ts = vec![t0, t1]; for i in 1..400 { ts.push(t0 + (t1 - t0) * i as f64 / 400.0); } for i in 1..34 { let k = 0.5f64.powi(i); ts.push(t0 + (t1 - t0) * k); ts.push(t1 - (t1 - t0) * k); } ts.sort_by(f64::total_cmp); ts.dedup();
                let ds: Vec<f64> = ts.iter().map(|t| d(*t)).collect(); let mut br = vec![];
                for i in 1..ts.len() { if ds[i - 1] * ds[i] < 0.0 { br.push((ts[i - 1], ts[i])); }
                    if i + 1 < ts.len() && ds[i - 1] * ds[i] > 0.0 && ds[i] * ds[i + 1] > 0.0 && ds[i].abs() <= ds[i - 1].abs() && ds[i].abs() <= ds[i + 1].abs() { let sg = ds[i].signum(); let (mut a, mut z) = (ts[i - 1], ts[i + 1]);
                        for _ in 0..80 { let (m, n) = (a + (z - a) / 3.0, z - (z - a) / 3.0); if d(m) * sg < d(n) * sg { z = n } else { a = m } } let m = (a + z) / 2.0; if d(m) * sg < -1e-12 { br.push((ts[i - 1], m)); br.push((m, ts[i + 1])); } } }
                let mut roots = vec![]; for (mut a, mut z) in br { let s = d(a) > 0.0; for _ in 0..100 { let m = (a + z) / 2.0; if (d(m) > 0.0) == s { a = m } else { z = m } }
                    let x = c.point(a); let along = (x - p).dot(dir); if along < 2e-8 || along > len - 2e-8 { continue; }
                    let near = [oe.start, oe.end].into_iter().map(|k| { let e = x - b.vertex(k).unwrap().point; e.dot(e).sqrt() - b.vertex(k).unwrap().tolerance.get() }).fold(f64::INFINITY, f64::min);
                    roots.push((a, near)); }
                    // how deep the shallower side of each crossing goes: past both edges' tolerances, or it is none
                    roots.sort_by(|x, y| x.0.total_cmp(&y.0)); let lobe = |u: f64, v: f64| (1..200).map(|i| d(u + (v - u) * i as f64 / 200.0).abs()).fold(0.0, f64::max);
                    for (i, &(t, near)) in roots.iter().enumerate() { let u = if i == 0 { t0 } else { roots[i - 1].0 }; let v = roots.get(i + 1).map_or(t1, |x| x.0); let deep = lobe(u, t).min(lobe(t, v));
                        if near > 2e-8 && deep > oe.tolerance.get() + le.tolerance.get() { worst = Some(worst.map_or(deep, |w: f64| w.max(deep))); } if std::env::var("DEEP").is_ok() { println!("RVD near {near:.1e} deep {deep:.1e} tol {:.1e}", oe.tolerance.get() + le.tolerance.get()); } } } } }
    worst }

// Points beside each corner of the block, inside it, that must be in or out of the result: how many are wrong.
#[allow(dead_code)]
fn dropped(n: &str, a: &Body, b: &Body, c: &Body) -> usize {
    use ryukei::intersect::{Inclusion, point_in_body};
    let h: f64 = a.vertices().map(|v| a.vertex(v).unwrap().point.z).fold(f64::MIN, f64::max);
    let r: f64 = a.vertices().map(|v| a.vertex(v).unwrap().point).map(|p| p.x.hypot(p.y)).fold(0.0, f64::max);
    let out = |p: Point3| ((p.z - h * (1.0 - p.x.hypot(p.y) / r)) / (1.0 + (h / r) * (h / r)).sqrt()).max(-p.z);
    let mut wrong = 0;
    for v in b.vertices() {
        let p0 = b.vertex(v).unwrap().point; let away = out(p0); if away.abs() < 5e-8 { continue; }
        let mut dirs = Vec::new();
        for e in b.edges() { let e = b.edge(e).unwrap(); let o = if e.start == v { e.end } else if e.end == v { e.start } else { continue }; dirs.push(b.vertex(o).unwrap().point - p0); }
        let s = dirs.iter().map(|d| d.length() / 4.0).fold(away.abs() / 4.0, f64::min);
        let mut p = p0; for d in &dirs { p = p + *d * (s / d.length()); }
        if !(out(p) * away > 0.0 && out(p).abs() > 2e-8) { continue; }
        let want = match n { "int" => away < 0.0, "sub" => false, _ => true };
        let is = if c.faces().next().is_none() { Ok(Inclusion::Outside) } else { point_in_body(c, p) };
        match is { Ok(Inclusion::Inside) if !want => wrong += 1, Ok(Inclusion::Outside) if want => wrong += 1, _ => {} }
    }
    wrong
}

fn finer(a: &Body, b: &Body) -> Option<f64> { let pa: Vec<_> = a.vertices().map(|v| a.vertex(v).unwrap().point).collect(); let h = pa.iter().map(|p| p.z).fold(f64::MIN, f64::max); let r = pa.iter().map(|p| p.x.hypot(p.y)).fold(0.0, f64::max);
 let pb: Vec<_> = b.vertices().map(|v| b.vertex(v).unwrap().point).collect(); let mm = |f: fn(&Point3) -> f64| (pb.iter().map(f).fold(f64::MAX, f64::min), pb.iter().map(f).fold(f64::MIN, f64::max)); let (x, y, z) = (mm(|p| p.x), mm(|p| p.y), mm(|p| p.z));
 if pb.iter().any(|p| [(p.x, x), (p.y, y), (p.z, z)].iter().any(|(c, (l, u))| (c - l).abs().min((c - u).abs()) > 1e-9)) { return None; }
 // for each y, the x where the side is above the block's floor: |x| <= sqrt((r(1-z0/h))^2 - y^2)
 let top = r * (1.0 - z.0.max(0.0) / h); let n = 4000; let m = 400; let mut v = 0.0; for i in 0..n { let yy = y.0 + (y.1 - y.0) * (i as f64 + 0.5) / n as f64; if yy.abs() >= top { continue; } let w = (top * top - yy * yy).sqrt(); let (l, u) = (x.0.max(-w), x.1.min(w)); if u <= l { continue; }
  for j in 0..m { let xx = l + (u - l) * (j as f64 + 0.5) / m as f64; let t = (h * (1.0 - xx.hypot(yy) / r)).min(z.1) - z.0.max(0.0); v += t.max(0.0) * (u - l) / m as f64 * (y.1 - y.0) / n as f64; } } Some(v) }
fn judge(key: &str, a: &Body, b: &Body, both: f64, va: f64, vb: f64, area: f64) {
    for (n, o, want) in [("int", BooleanOp::Intersect, both), ("sub", BooleanOp::Subtract, va - both), ("uni", BooleanOp::Unite, va + vb - both)] {
        let r = match op(o, a, b) { Err(e) => format!("ERR {e}"), Ok(c) => { let v = vol(&c); let slack = 5e-3 * both + 3e-8 * area + if n == "int" { 0.0 } else { 1e-8 * va };
            format!("{} {} faces={} off={:.1e} of {:.2e}{}", if (v - want).abs() <= slack { "OK" } else { "WRONG" }, h(&c), c.faces().count(), v - want, both, if !check::check(&c).is_empty() { " FAULTY" } else if !check::check_intersections(&c).is_empty() { " CROSSED" } else if v.is_nan() { " NOMEASURE" } else if selfx(&c).is_some() { " SELFX" } else { "" }) } };
        if let Ok(c) = op(o, a, b) { if std::env::var("DEEP").is_ok() { println!("RVF {key} {n} want {want:.12e} fine{}", fine(&c)); } if std::env::var("CORNER").is_ok() { let d = dropped(n, a, b, &c); if d > 0 { println!("RVK {key} {n} | {d}"); } } if let Some(w) = selfx(&c) { println!("RVX {key} {n} {w:.1e}"); } } println!("RV {key} {n} | {r}"); if n == "int" { if let Ok(c) = op(o, a, b) { println!("RVFINER {key} body {:.6e} sum {:?}", vol(&c), finer(a, b)); } } } }
#[test]
fn rv44() {
    let part = std::env::var("PART").unwrap(); let secs: u64 = std::env::var("SECS").unwrap().parse().unwrap(); let t0 = std::time::Instant::now();
    let up = Vector3::new(0.0, 0.0, 1.0);
    let sh: u64 = std::env::var("SHARD").map_or(0, |x| x.parse().unwrap()); for s in std::env::var("FROM").map_or(sh * 1000, |x| x.parse().unwrap())..std::env::var("TO").map_or(100000u64, |x| x.parse().unwrap()) { if t0.elapsed().as_secs() > secs { break; } if let Ok(o) = std::env::var("ONLY") { if !o.split(',').any(|x| x == s.to_string()) { if s > 3000 { break; } continue; } } let mut q = R(s * 7919 + 17);
        match part.as_str() {
        // a block of any size, standing or tilted, at a point of a cone's side
        "side" | "pit" => { let r = [0.01, 0.1, 1.0][q.k(3)]; let hh = r * q.l(0.05, 20.0); let t = q.u(0.02, 0.98); let u = q.u(0.0, 6.28); let (su, cu) = u.sin_cos(); let e = Vector3::new(cu, su, 0.0);
            let p = Point3::ORIGIN + e * (r * t) + up * (hh * (1.0 - t)); let big = r.min(hh); let (w, d, l) = (q.l(1e-3, 1.5) * big, q.l(1e-3, 1.5) * big, q.l(1e-2, 2.0) * big);
            let z = match q.k(3) { 0 => up, 1 => (e * hh + up * r) * (1.0 / hh.hypot(r)), _ => Vector3::new(q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)) };
            let x = if q.k(2) == 0 { Vector3::new(-su, cu, 0.0) } else { Vector3::new(q.u(-1.0, 1.0), q.u(-1.0, 1.0), 0.1) };
            let Ok(f) = Frame::new(p, z, x) else { continue }; let o = p - f.x().get() * (w * q.n()) - f.y().get() * (d * q.n()) - f.z().get() * (l * q.u(0.1, 0.9));
            let g = Frame::new(o, z, x).unwrap(); let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            let both = shared(r, hh, [w, d, l], &g); let vc = std::f64::consts::PI * r * r * hh / 3.0; let area = w * d + d * l + l * w;
            if part == "side" { judge(&format!("side{s} r{r} h{hh:.4} {w:.1e}x{d:.1e}x{l:.1e}"), &c, &b, both, vc, w * d * l, area); }
            else { // the cone as a pit in a block that ends at its base: what of the tool is in the block but not the cone
                let m = 4.0 * r; let (top, bot) = (-0.0, hh * 1.5); let stock = primitive::block(OpKey(3), m, m, bot - top, &Rigid::translation(Vector3::new(-m / 2.0, -m / 2.0, top))).unwrap().0;
                let Ok(pit) = op(BooleanOp::Subtract, &stock, &c) else { println!("RV pit{s} stock | ERR"); continue };
                // keep the tool wholly inside the stock so its share is its volume less the cone's
                let ok = (0..8).all(|i| { let v = g.origin() + g.x().get() * (w * (i & 1) as f64) + g.y().get() * (d * (i >> 1 & 1) as f64) + g.z().get() * (l * (i >> 2) as f64); v.z > 1e-4 * r && v.z < bot - 1e-4 * r && v.x.abs() < 0.49 * m && v.y.abs() < 0.49 * m }); if !ok { continue; }
                judge(&format!("pit{s} r{r} h{hh:.4} {w:.1e}x{d:.1e}x{l:.1e}"), &pit, &b, w * d * l - both, m * m * (bot - top) - vc, w * d * l, area); } }
        // blocks with a side 0 to 0.2 mm past the plane through the axis
        "axis" => { let r = [0.01, 0.1][q.k(2)]; let hh = r * q.l(0.1, 5.0); let past = [0.0, 1e-7, 1e-6, 1e-5, 5e-5, 1e-4, 1.5e-4, 2e-4, -1e-6, -1e-5, -1e-4][q.k(11)]; let (w, d) = (q.u(0.05, 0.6) * r, q.u(0.05, 1.2) * r); let x0 = [q.u(0.02, 0.9) * r, -0.3 * r][q.k(5) / 4]; let z0 = [q.u(0.01, 0.4) * hh, -0.1 * hh][q.k(3) / 2]; let l = [2.0 * hh, 0.3 * hh][q.k(4) / 3];
            let u = [0.0f64, 0.7][q.k(2)]; let (su, cu) = u.sin_cos(); let (ex, ey) = (Vector3::new(cu, su, 0.0), Vector3::new(-su, cu, 0.0));
            let g = Frame::new(Point3::ORIGIN + ex * x0 - ey * past + up * z0, up, ex).unwrap(); let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            judge(&format!("axis{s} r{r} h{hh:.4} past{past:e} at{x0:.4}"), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, w * d + d * l + l * w); }
        // closed forms that used to drop a curve: equal cylinders whose axes nearly line up, and planes nearly along a ruling
        "cyl" => { let r = q.l(1e-3, 0.1); let ang = q.l(1e-7, 0.3); let (la, lb) = (r * q.l(1.0, 20.0), r * q.l(1.0, 20.0)); let (sa, ca) = ang.sin_cos(); let a = primitive::cylinder(OpKey(1), r, la, &Rigid::IDENTITY).unwrap().0;
            let z = Vector3::new(sa, 0.0, ca); let o = Point3::ORIGIN + up * (la * q.u(0.0, 1.0)) - z * (lb * q.u(-0.1, 1.0)); let b = primitive::cylinder(OpKey(2), r, lb, &Rigid::from_frame(&Frame::new(o, z, Vector3::new(ca, 0.0, -sa)).unwrap())).unwrap().0;
            let (va, vb) = (vol(&a), vol(&b)); let rs: Vec<_> = [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite].into_iter().map(|o| op(o, &a, &b)).collect();
            let v: Vec<f64> = rs.iter().map(|x| x.as_ref().map_or(f64::NAN, vol)).collect();
            for (i, n) in ["int", "sub", "uni"].iter().enumerate() { println!("RV cyl{s} r{r:.4} ang{ang:.1e} {n} | {}", match &rs[i] { Err(e) => format!("ERR {e}"), Ok(c) => { let bad = !v[0].is_nan() && ((n == &"sub" && (v[1] + v[0] - va).abs() > 1e-6 * va) || (n == &"uni" && (v[2] + v[0] - va - vb).abs() > 1e-6 * va)); format!("{} {} faces={} off=0 of {:.3e}{}", if bad { "WRONG" } else { "OK" }, h(c), c.faces().count(), v[i], if check::check(c).is_empty() { "" } else { " FAULTY" }) } }); } }
        "ruling" => { let r = [0.01, 0.1][q.k(2)]; let hh = r * q.l(0.1, 10.0); let al = r.atan2(hh); let ti = al + [0.0, 1e-9, -1e-9, 1e-7, -1e-7, 1e-5, -1e-5, 1e-3, -1e-3, 0.03, -0.03][q.k(11)]; let (st, ct) = ti.sin_cos();
            // a big block whose lower face leans along the side opposite, cutting an ellipse, parabola or hyperbola
            let along = Vector3::new(st, 0.0, ct); let nn = Vector3::new(ct, 0.0, -st); let off = r * q.l(1e-3, 0.6); let (w, d, l) = (4.0 * (r + hh), 3.0 * r, 3.0 * r); let p = Point3::ORIGIN + up * hh + Vector3::new(1.0, 0.0, 0.0) * 0.0 + nn * off;
            let g = Frame::new(p - along * (w / 2.0) - Vector3::new(0.0, d / 2.0, 0.0), nn, along).unwrap(); let y = g.y().get().y; let g = if y < 0.0 { Frame::new(p - along * (w / 2.0) + Vector3::new(0.0, d / 2.0, 0.0), nn, along).unwrap() } else { g };
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            judge(&format!("ruling{s} r{r} h{hh:.4} d{:.0e} off{off:.1e}", ti - al), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, r * r * 4.0); }
        // a box whose upright side's hyperbola just reaches the box's floor or lid, or another side's plane: the region's wall grazes the section
        "graze" => { let r = [0.01, 0.1][q.k(2)]; let hh = r * q.l(0.1, 5.0); let x0 = r * q.u(0.05, 0.9); let e = [0.0, 1e-10, 1e-9, 5e-9, 1e-8, 1.5e-8, 2e-8, 2.5e-8, 3e-8, 4e-8, 1e-7, 1e-6][q.k(12)] * [1.0, -1.0][q.k(2)]; let top = hh * (1.0 - x0 / r);
            let w = r * q.l(1e-3, 0.5); let d = r * q.l(1e-3, 1.0); let dy = [0.5, 0.0, 0.2, 1.0][q.k(4)] * d; let l = [0.2 * top, 1e-3 * top][q.k(2)]; let lid = q.k(2) == 0; let z0 = if lid { top - l + e } else { top + e };
            let g = Frame::new(Point3::new(x0, -dy, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap(); let g = if q.k(3) == 0 { Frame::new(Point3::new(x0 - w, -dy, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap() } else { g };
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            if std::env::var("DEEP").is_ok() { println!("RVP graze{s} cone {r:?} {hh:?} box {:?} at {:?}", [w,d,l], g.origin()); }
            judge(&format!("graze{s} r{r} h{hh:.4} e{e:e} lid{lid} w{w:.1e} d{d:.1e} dy{:.1}", dy / d), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, w * d + d * l + l * w); }
        // the same with drawing-sized numbers: whole tenths of a millimetre, the box's floor or lid exactly where its side's plane meets the cone highest
        "round" => { let (r, hh) = [(0.1, 0.1), (0.05, 0.1), (0.1, 0.05), (0.01, 0.02), (0.02, 0.01), (0.03, 0.06), (0.05, 0.05), (0.01, 0.01)][q.k(8)]; let n = [5, 10, 20][q.k(3)]; let i = 1 + q.k(n - 1); let x0 = r * i as f64 / n as f64; let top = hh * (n - i) as f64 / n as f64;
            let mm = |v: f64| (v * 1e4).round().max(1.0) / 1e4; let w = mm(r * q.l(0.01, 0.5)); let d = mm(r * q.l(0.01, 1.0)); let dy = [0.5, 0.0, 0.2, 1.0][q.k(4)] * d; let lid = q.k(2) == 0; let l = mm([0.5 * top, 0.2 * top, 2.0 * hh][q.k(if lid { 2 } else { 3 })]); let z0 = if lid { top - l } else { top }; let inner = q.k(2) == 0;
            let g = Frame::new(Point3::new(if inner { x0 - w } else { x0 }, -dy, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap();
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            judge(&format!("round{s} r{r} h{hh} at{x0:.4} z{z0:.4} w{w:.4} d{d:.4} l{l:.4} dy{:.1} lid{lid} inner{inner}", dy / d), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, w * d + d * l + l * w); }
        "near" => { let (r, hh) = [(0.1, 0.1), (0.05, 0.1), (0.1, 0.05), (0.01, 0.02), (0.02, 0.01), (0.03, 0.06), (0.05, 0.05), (0.01, 0.01)][q.k(8)]; let n = [5, 10, 20][q.k(3)]; let i = 1 + q.k(n - 1); let x0 = r * i as f64 / n as f64; let top = hh * (n - i) as f64 / n as f64;
            let mm = |v: f64| (v * 1e4).round().max(1.0) / 1e4; let w = mm(r * q.l(0.01, 0.5)); let d = mm(r * q.l(0.01, 1.0)); let dy = [0.5, 0.0, 0.2, 1.0][q.k(4)] * d; let lid = q.k(2) == 0; let l = mm([0.5 * top, 0.2 * top, 2.0 * hh][q.k(if lid { 2 } else { 3 })]); let z0 = if lid { top - l } else { top }; let inner = q.k(2) == 0;
            let e = [1e-10, 1e-9, 5e-9, 1e-8, 1.5e-8, 2e-8, 3e-8, 4e-8, 6e-8, 1e-7, 1e-6][q.k(11)] * [1.0, -1.0][q.k(2)]; let z0 = z0 + e; let g = Frame::new(Point3::new(if inner { x0 - w } else { x0 }, -dy, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap();
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            judge(&format!("near{s} e{e:e} r{r} h{hh} at{x0:.4} z{z0:.4} w{w:.4} d{d:.4} l{l:.4} dy{:.1} lid{lid} inner{inner}", dy / d), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, w * d + d * l + l * w); }
        "slip" | "touch" => { let (r, hh) = [(0.1, 0.1), (0.05, 0.1), (0.1, 0.05), (0.01, 0.02), (0.02, 0.01), (0.03, 0.06), (0.05, 0.05), (0.01, 0.01)][q.k(8)]; let mm = |v: f64| (v * 1e4).round().max(1.0) / 1e4;
            let (w, d, l, x0, y0, z0, e) = if part == "slip" { // a side a hair off the axis's plane
                let e = [1e-9, 1e-8, 3e-8, 1e-7, 3e-7, 1e-6, 2e-6, 5e-6, 1e-5][q.k(9)] * [1.0, -1.0][q.k(2)]; let z0 = mm(hh * q.u(0.05, 0.6)); let x0 = mm(r * q.u(0.05, 0.9)) * [1.0, 1.0, -1.0][q.k(3)];
                (mm(r * q.u(0.05, 0.6)), mm(r * q.u(0.05, 1.0)), mm(hh * [0.2, 0.85, 2.0][q.k(3)]), x0, e, z0, e)
            } else { // a lid or floor -130 to +30 nm off the height the side's plane touches the cone at
                let e = [-1.3e-7, -1e-7, -8e-8, -6e-8, -4e-8, -3e-8, -2e-8, -1.5e-8, -1e-8, -5e-9, 0.0, 5e-9, 1e-8, 1.5e-8, 2e-8, 3e-8][q.k(16)]; let n = [5, 10, 20][q.k(3)]; let i = 1 + q.k(n - 1); let x = r * i as f64 / n as f64; let top = hh * (n - i) as f64 / n as f64;
                let (w, d) = (mm(r * q.l(0.01, 0.5)), mm(r * q.l(0.01, 1.0))); let l = mm(top * [0.2, 0.5][q.k(2)]); (w, d, l, if q.k(3) == 0 { x - w } else { x }, -[0.5, 0.0, 0.2, 1.0][q.k(4)] * d, top - l + e, e) };
            let (w, d, l, x0, y0, z0, r, hh) = if s == 0 && part == "slip" { (0.02, 0.05, 0.085, 0.06, -1e-6, 0.02, 0.1, 0.1) } else { (w, d, l, x0, y0, z0, r, hh) };
            let g = Frame::new(Point3::new(x0, y0, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap();
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            judge(&format!("{part}{s} e{e:e} r{r} h{hh} box {w}x{d}x{l} at {x0} {y0:e} {z0}"), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, w * d + d * l + l * w); }
        "steep" => { // the author's six, then steep and flat cones with the lid's edge crossing the touching point
            let mut e = 0.0; let (r, hh, w, d, l, x0, y0, z0) = match s { 0 => (0.01, 0.1, 0.0016, 0.0008, 0.008, 0.0064, -0.00016, 0.012 - 5e-8), 1 => (0.01, 0.1, 0.003, 0.001, 0.028, 0.003, -0.00035, 0.042 - 2e-8), 2 => (0.01, 0.1, 0.0028, 0.0008, 0.008, 0.008, -0.00016, 0.012 - 5e-8),
                3 => (0.01, 0.05, 0.002, 0.002, 0.008, 0.006, -0.001, 0.012 - 4e-8), 4 => (0.01, 0.1, 0.003, 0.001, 0.028, 0.003, -0.00035, 0.042 - 8e-8), 5 => (0.1, 0.03, 0.0028, 0.0008, 0.0024, 0.08, -0.00016, 0.0036 + 2e-8),
                _ => { let r = [0.002, 0.01, 0.05, 0.1][q.k(4)]; let hh = r * [0.1, 0.3, 1.0, 2.0, 5.0, 10.0, 10.0, 20.0][q.k(8)]; let f = [0.9, 0.8, 0.6, 0.5, 0.3, 0.15][q.k(6)]; e = q.u(-3e-7, 6e-8); if q.k(6) == 0 { e *= 10.0; }
                    let top = hh * (1.0 - f); let (w, d) = (r * q.l(0.02, 0.5), r * q.l(0.02, 0.5)); let l = top * [0.4, 0.4, 0.2, 0.9][q.k(4)]; (r, hh, w, d, l, if q.k(2) == 0 { r * f - w } else { r * f }, -d * [0.2, 0.5, 0.35, 0.02, 0.9][q.k(5)], top - l + e) } };
            let g = Frame::new(Point3::new(x0, y0, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap();
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let c = primitive::cone(OpKey(1), r, hh, &Rigid::IDENTITY).unwrap().0;
            judge(&format!("steep{s} e{e:.3e} r{r} h{hh} box {w}x{d}x{l} at {x0} {y0} {z0}"), &c, &b, shared(r, hh, [w, d, l], &g), std::f64::consts::PI * r * r * hh / 3.0, w * d * l, w * d + d * l + l * w); }
        _ => panic!() } } }
