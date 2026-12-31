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
#[allow(dead_code)]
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
fn judge(key: &str, a: &Body, b: &Body, both: f64, va: f64, vb: f64, area: f64) {
    for (n, o, want) in [("int", BooleanOp::Intersect, both), ("sub", BooleanOp::Subtract, va - both), ("uni", BooleanOp::Unite, va + vb - both)] {
        let r = match op(o, a, b) { Err(e) => format!("ERR {e}"), Ok(c) => { let v = vol(&c); let slack = 5e-3 * both + 3e-8 * area + if n == "int" { 0.0 } else { 1e-8 * va };
            format!("{} {} faces={} off={:.1e} of {:.2e}{}", if (v - want).abs() <= slack { "OK" } else { "WRONG" }, h(&c), c.faces().count(), v - want, both, if !check::check(&c).is_empty() { " FAULTY" } else if !check::check_intersections(&c).is_empty() { " CROSSED" } else if v.is_nan() { " NOMEASURE" } else if selfx(&c).is_some() { " SELFX" } else { "" }) } };
        if let Ok(c) = op(o, a, b) { if std::env::var("DEEP").is_ok() { println!("RVF {key} {n} want {want:.12e} fine{}", fine(&c)); } if std::env::var("CORNER").is_ok() { let d = dropped(n, a, b, &c); if d > 0 { println!("RVK {key} {n} | {d}"); } } if let Some(w) = selfx(&c) { println!("RVX {key} {n} {w:.1e}"); } } println!("RV {key} {n} | {r}"); } }

// sharing by lines along the box's z, for any solid given by the crossings of a line with it
fn by_lines(g: &Frame, [w, d, l]: [f64; 3], cuts: impl Fn(Point3, Vector3) -> Vec<f64>, ins: impl Fn(Point3) -> bool) -> f64 {
    let n = 240; let (o, x, y, z) = (g.origin(), g.x().get(), g.y().get(), g.z().get()); let mut s = 0.0;
    for i in 0..n { for j in 0..n { let p = o + x * (w * (i as f64 + 0.5) / n as f64) + y * (d * (j as f64 + 0.5) / n as f64);
        let mut c = cuts(p, z); c.push(0.0); c.push(l); c.retain(|t| *t >= 0.0 && *t <= l); c.sort_by(f64::total_cmp);
        for v in c.windows(2) { if ins(p + z * ((v[0] + v[1]) / 2.0)) { s += v[1] - v[0]; } } } }
    s * w * d / (n * n) as f64 }
fn quad(a: f64, b: f64, c: f64) -> Vec<f64> { // a t² + 2 b t + c
    let dd = b * b - a * c; if dd < 0.0 { return vec![]; } let t = -(b + b.signum() * dd.sqrt()); let mut o = vec![]; if a != 0.0 { o.push(t / a); } if t != 0.0 { o.push(c / t); } o }
#[test]
fn rv2500() {
    let part = std::env::var("PART").unwrap(); let secs: u64 = std::env::var("SECS").unwrap().parse().unwrap(); let t0 = std::time::Instant::now();
    let sh: u64 = std::env::var("SHARD").map_or(0, |x| x.parse().unwrap()); let id = Rigid::IDENTITY;
    let es = [0.0, 1e-9, 3e-9, 8e-9, 1.2e-8, 2e-8, 5e-8, 1e-7, 1e-6, 1e-5];
    for s in (sh * 1000)..100000u64 { if t0.elapsed().as_secs() > secs { break; } let mut q = R(s * 104729 + 3);
        let r = [0.01, 0.05, 0.1, 0.0137][q.k(4)]; let e = es[q.k(10)] * [1.0, -1.0][q.k(2)]; let tn = if q.k(3) == 0 { 0.0 } else { q.u(0.0, 6.28) }; let (su, cu) = tn.sin_cos();
        // a frame whose x axis is turned about z, sometimes the whole pair moved by a rigid motion with rounding in it
        let ex = Vector3::new(cu, su, 0.0); let ey = Vector3::new(-su, cu, 0.0); let up = Vector3::new(0.0, 0.0, 1.0);
        let (w, d) = (r * q.l(1e-2, 0.9), r * q.l(1e-2, 1.2)); let dy = [0.5, 0.0, 0.3, 1.0][q.k(4)] * d; let inner = q.k(2) == 0;
        let x0 = r * [0.25, 0.5, 0.6, 0.8, q.u(0.05, 0.95)][q.k(5)];
        match part.as_str() {
        // the side's plane cuts a sphere in a circle whose top just reaches the lid
        "sphere" => { let top = (r * r - x0 * x0).sqrt(); let l = top * q.l(0.05, 1.5); let lid = q.k(2) == 0; let z0 = if lid { top - l + e } else { -top + e }; let l = if lid { l } else { l };
            let g = Frame::new(Point3::ORIGIN + ex * if inner { x0 - w } else { x0 } - ey * dy + up * z0, up, ex).unwrap(); let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let a = primitive::sphere(OpKey(1), r, &id).unwrap().0;
            let both = by_lines(&g, [w, d, l], |p, z| quad(1.0, p.x * z.x + p.y * z.y + p.z * z.z, p.x * p.x + p.y * p.y + p.z * p.z - r * r), |p| p.x * p.x + p.y * p.y + p.z * p.z <= r * r);
            judge(&format!("sphere{s} r{r} x{x0:.4} e{e:e} lid{lid} in{inner} t{tn:.2}"), &a, &b, both, 4.0 / 3.0 * std::f64::consts::PI * r * r * r, w * d * l, w * d + d * l + l * w); }
        // a corner of the box just off a sphere (or a leaning-free cylinder of the same radius is not asked), its edge along the section's lowest point
        "corner" => { let e = q.l(1e-10, 1e-7) * [1.0, -1.0][q.k(2)]; let x0 = r * [0.25, 0.5, 0.6, q.u(0.05, 0.95)][q.k(4)]; let top = (r * r - x0 * x0).sqrt(); let w = r * q.l(1e-2, 0.9); let d = r * q.l(1e-2, 1.2); let l = top * q.l(0.05, 1.5); let two = q.k(2) == 0; let dy = if two { 0.0 } else { d };
            let g = Frame::new(Point3::new(if inner { x0 - w } else { x0 }, -dy, -top + e), up, Vector3::new(1.0, 0.0, 0.0)).unwrap(); let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0; let a = primitive::sphere(OpKey(1), r, &id).unwrap().0;
            let both = by_lines(&g, [w, d, l], |p, z| quad(1.0, p.x * z.x + p.y * z.y + p.z * z.z, p.x * p.x + p.y * p.y + p.z * p.z - r * r), |p| p.x * p.x + p.y * p.y + p.z * p.z <= r * r);
            judge(&format!("corner{s} r{r} o{:?} s{:?} e{e:.1e} in{inner}", [g.origin().x, g.origin().y, g.origin().z], [w, d, l]), &a, &b, both, 4.0 / 3.0 * std::f64::consts::PI * r * r * r, w * d * l, w * d + d * l + l * w); }
        // a leaning cylinder: the side's plane cuts an ellipse, whose highest point just reaches the lid
        "cylinder" => { let lean = q.u(0.1, 1.3); let (sl, cl) = lean.sin_cos(); let ln = r * 12.0; let ax = Vector3::new(0.0, sl, cl); // axis leans toward y; the plane x = x0 cuts two rulings; so lean toward x too
            let ph = q.u(0.2, 1.4); let ax = Vector3::new(ax.y * ph.sin(), ax.y * ph.cos(), ax.z); let f = Frame::new(Point3::ORIGIN - ax * (ln / 2.0), ax, Vector3::new(1.0, 0.3, 0.0)).unwrap(); let ax = f.z().get(); let a = primitive::cylinder(OpKey(1), r, ln, &Rigid::from_frame(&f)).unwrap().0;
            // the ellipse in x = x0: minimise/maximise z on {|p - (p.a)a| = r}
            let ins = move |p: Point3| { let h = p.x * ax.x + p.y * ax.y + p.z * ax.z; p.x * p.x + p.y * p.y + p.z * p.z - h * h <= r * r && h.abs() <= ln / 2.0 };
            // quadratic form Q = I - a aᵀ; maximise z with x fixed: dQ/dy = 0
            let (qyy, qyz, qzz, qxy, qxz, qxx) = (1.0 - ax.y * ax.y, -ax.y * ax.z, 1.0 - ax.z * ax.z, -ax.x * ax.y, -ax.x * ax.z, 1.0 - ax.x * ax.x);
            // y = -(qxy x + qyz z)/qyy; substitute
            let (a2, b1, c0) = (qzz - qyz * qyz / qyy, (qxz - qxy * qyz / qyy) * x0, (qxx - qxy * qxy / qyy) * x0 * x0 - r * r);
            let rt = quad(a2, b1, c0); if rt.len() < 2 { continue; } let top = rt[0].max(rt[1]); let ytop = -(qxy * x0 + qyz * top) / qyy; if top.abs() > 4.0 * r || ytop.abs() > 4.0 * r { continue; }
            let l = r * q.l(0.05, 1.0); let lid = q.k(2) == 0; let z0 = if lid { top - l + e } else { top + e }; let g = Frame::new(Point3::new(if inner { x0 - w } else { x0 }, ytop - dy, z0), up, Vector3::new(1.0, 0.0, 0.0)).unwrap();
            let b = primitive::block(OpKey(2), w, d, l, &Rigid::from_frame(&g)).unwrap().0;
            let both = by_lines(&g, [w, d, l], |p, z| { let (pa, za) = (p.x * ax.x + p.y * ax.y + p.z * ax.z, z.x * ax.x + z.y * ax.y + z.z * ax.z); quad(1.0 - za * za, p.x * z.x + p.y * z.y + p.z * z.z - pa * za, p.x * p.x + p.y * p.y + p.z * p.z - pa * pa - r * r) }, ins);
            judge(&format!("cylinder{s} r{r} x{x0:.4} e{e:e} lid{lid} in{inner} lean{lean:.2}"), &a, &b, both, std::f64::consts::PI * r * r * ln, w * d * l, w * d + d * l + l * w); }
        // a frustum, its base at z = 0: the curve ends on the top face or side, never at a tip, and the pair is turned as a whole
        "frustum" => { let hh = r * q.l(0.2, 5.0); let r2 = r * q.u(0.05, 0.7); let k = (r - r2) / hh; let x0 = r2 + (r - r2) * q.u(0.1, 0.9); let top = (r - x0) / k; let l = top * q.l(0.05, 0.9); let lid = q.k(3) > 0; let z0 = if lid { top - l + e } else { top + e };
            let g = Frame::new(Point3::ORIGIN + ex * if inner { x0 - w } else { x0 } - ey * dy + up * z0, up, ex).unwrap(); let kk = k; let apexz = r / k;
            let both = by_lines(&g, [w, d, l], |p, z| { let mut c = vec![]; if z.z.abs() > 1e-12 { c.push(-p.z / z.z); c.push((hh - p.z) / z.z); } let u = apexz - p.z; c.extend(quad(z.x * z.x + z.y * z.y - kk * kk * z.z * z.z, p.x * z.x + p.y * z.y + kk * kk * u * z.z, p.x * p.x + p.y * p.y - kk * kk * u * u)); c }, |p| p.z >= 0.0 && p.z <= hh && p.x.hypot(p.y) <= r - kk * p.z);
            let ang = q.u(0.0, 3.0); let m = Rigid::from_frame(&Frame::new(Point3::new(q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)), Vector3::new(ang.sin(), 0.3, ang.cos()), Vector3::new(0.1, 1.0, 0.2)).unwrap()); let m = if q.k(2) == 0 { id } else { m };
            let b = primitive::block(OpKey(2), w, d, l, &m.then_after(&Rigid::from_frame(&g))).unwrap().0; let a = primitive::frustum(OpKey(1), r, r2, hh, &m).unwrap().0;
            judge(&format!("frustum{s} r{r} r2{r2:.4} h{hh:.4} x{x0:.4} e{e:e} lid{lid} in{inner} t{tn:.2}"), &a, &b, both, std::f64::consts::PI * hh * (r * r + r * r2 + r2 * r2) / 3.0, w * d * l, w * d + d * l + l * w); }
        // T14501: the cone's tip nearly in a tiny block's corner, x shift last as then_after has it
        "tiny" => { let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z)); let one = s == sh * 1000; let k = if one { 1.0 } else { q.l(0.3, 30.0) };
            let (r, hh) = if one { (0.009668185153680169, 0.6367980023483614) } else { (0.01, 0.01 / q.l(0.01, 0.3)) }; let sz = if one { [4.1536729879751285e-7, 4.110861042028834e-7, 2.535828370205679e-6] } else { [q.l(1e-7, 3e-6) * k, q.l(1e-7, 3e-6) * k, q.l(3e-7, 1e-5) * k] };
            let (dx, tu, dz) = if one { (-2.6995398984014668e-8, 1.7926282358558858, -2.3505631535011966e-6) } else { (-q.u(0.0, 1.2) * sz[2] * r / hh, q.u(0.0, 6.28), -sz[2] * q.u(0.3, 0.99)) };
            let p = t(dx, 0.0, 0.0).then_after(&Rigid::rotation(ryukei::geom::UnitVector3::Z, tu)).then_after(&t(0.0, 0.0, dz)); let (st, ct) = tu.sin_cos(); let g = Frame::new(Point3::new(dx, 0.0, dz), up, Vector3::new(ct, st, 0.0)).unwrap(); let kk = r / hh;
            let a = primitive::cone(OpKey(1), r, hh, &t(0.0, 0.0, -hh)).unwrap().0; let b = primitive::block(OpKey(2), sz[0], sz[1], sz[2], &p).unwrap().0;
            // lines along z miss little: exact in z, 240² across the part near the axis is coarse, so refine by the cone's own radius there
            let n = 1200; let rm = -dz * kk; let mut both = 0.0; for i in 0..n { for j in 0..n { let (x, y) = (rm * (2.0 * (i as f64 + 0.5) / n as f64 - 1.0), rm * (2.0 * (j as f64 + 0.5) / n as f64 - 1.0)); let (u, v) = ((x - dx) * ct + y * st, -(x - dx) * st + y * ct); if u > 0.0 && u < sz[0] && v > 0.0 && v < sz[1] { both += (rm - x.hypot(y)).max(0.0) / kk; } } } let both = both * (2.0 * rm / n as f64).powi(2); let _ = g;
            for (n, o) in [("int", BooleanOp::Intersect), ("sub", BooleanOp::Subtract), ("uni", BooleanOp::Unite)] { println!("RVT tiny{s} share {:.1e} of {:.1e} rad {:.0}nm {n} | {}", both, sz[0] * sz[1] * sz[2], rm * 1e9, match op(o, &a, &b) { Err(e) => format!("ERR {e}"), Ok(c) => { let v = vol(&c); let want = match n { "int" => both, "sub" => vol(&a) - both, _ => vol(&a) + vol(&b) - both }; format!("faces={} miss {:.1e} share of overlap {:.2}{}", c.faces().count(), v - want, (v - want).abs() / both, if check::check(&c).is_empty() { "" } else { " FAULTY" }) } }); } }
        _ => panic!() } }
}
