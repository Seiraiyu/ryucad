s=open('/tmp/s2344/zz_rv2504.rs').read()
pre=s[:s.index('#[test]')]
new=pre+r'''
// #2504's second look: a box's edge a few nm off a round solid, and one to three more tools about the places its cut ends.
struct T { b: Body, d: Box<dyn Fn(V) -> f64>, c: V, r: f64 }
fn boxed(k: u128, o: V, e: [V; 3], f: &Frame, w: V) -> Option<T> {
    let place = Rigid::translation(Vector3::new(o[0], o[1], o[2])).then_after(&Rigid::from_frame(f));
    let b = primitive::block(OpKey(k), w[0], w[1], w[2], &place).ok()?.0;
    let c = [0, 1, 2].map(|i| o[i] + (0..3).map(|j| e[j][i] * w[j] * 0.5).sum::<f64>());
    Some(T { b, c, r: 0.7 * (w[0].hypot(w[1]).hypot(w[2])), d: Box::new(move |p| { let q = [0, 1, 2].map(|k| p[k] - o[k]); (0..3).map(|j| { let l: f64 = (0..3).map(|k| e[j][k] * q[k]).sum(); (-l).max(l - w[j]) }).fold(f64::MIN, f64::max) }) })
}
#[test]
fn zz_aim() {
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
        let a = s.body(); let ts: Vec<Tool> = tools.iter().enumerate().map(|(j, t)| Tool { key: ToolKey(j as u128 + 1), body: &t.b, place: Rigid::IDENTITY }).collect(); let mut out = String::new();
        for (name, op) in [("S", BooleanOp::Subtract), ("I", BooleanOp::Intersect), ("U", BooleanOp::Unite)] {
            let before = len(); let got = boolean(OpKey(9), op, &a, &ts);
            if len() > before { use std::io::Write; let _ = std::fs::OpenOptions::new().append(true).open(log.as_ref().unwrap()).and_then(|mut f| f.write_all(format!("#{i} {name}\n").as_bytes())); }
            let c = match got { Err(e) => { let e = format!("{e:?}").replace("InvalidBoolean(", ""); out += &format!(" {name}:{}", e.split(|c: char| !c.is_alphanumeric()).next().unwrap()); continue; } Ok((c, _)) => c };
            out += &format!(" {name}:OK f{} h{:x}", c.faces().count(), format!("{c:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)));
            if list.is_none() { continue; }
            let mut g = R(i + 5); let (mut good, mut wrong, mut unsure, mut deep) = (0, 0, 0, (0.0, String::new()));
            for t in 0..6000 {
                let c3 = [g.u(-1.0, 1.0), g.u(-1.0, 1.0), g.u(-1.0, 1.0)];
                let x: V = match t % 4 { 0 => { let z = g.l(1e-7, 0.3) * r; [0, 1, 2].map(|k| p[k] + c3[k] * z) } 1 | 2 => { let m = &tools[g.k(tools.len())]; [0, 1, 2].map(|k| m.c[k] + c3[k] * m.r) } _ => [c3[0] * 1.4 * r, c3[1] * 1.4 * r, c3[2] * 1.4 * r + if matches!(s, S::Cyl(..) | S::Cone(..) | S::Fru(..)) { h / 2.0 } else { 0.0 }] };
                let ds = s.d(x); let dt: Vec<f64> = tools.iter().map(|m| (m.d)(x)).collect(); let near = dt.iter().fold(ds.abs(), |m, d| m.min(d.abs())); if near < 2e-7 { continue; }
                let (is, any) = (ds < 0.0, dt.iter().any(|&d| d < 0.0)); let should = match op { BooleanOp::Intersect => is && any, BooleanOp::Subtract => is && !any, BooleanOp::Unite => is || any };
                let inside = if c.faces().next().is_none() { Some(false) } else { match ryukei::intersect::point_in_body(&c, Point3::new(x[0], x[1], x[2])) { Ok(ryukei::intersect::Inclusion::Inside) => Some(true), Ok(ryukei::intersect::Inclusion::Outside) => Some(false), _ => None } };
                match inside { None => unsure += 1, Some(y) if y == should => good += 1, Some(y) => { wrong += 1; if near > deep.0 { deep = (near, format!("{x:?} body {y} should {should}")); } } }
            }
            println!("PT {i} {name} good {good} wrong {wrong} unsure {unsure} faults {} deepest {:.2e} {}", check::check(&c).len(), deep.0, deep.1);
        }
        println!("AIM{i} {s:?} tools {} off {off:.2e}{out}", tools.len());
    }
}
'''
open('/tmp/s2344/zz_aim.rs','w').write(new)
