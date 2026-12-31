use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::measure::{Entity, ExtentOptions, extent};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
struct R(u64);
impl R {
    fn n(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }
    fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n() }
    fn l(&mut self, a: f64, b: f64) -> f64 { (a.ln() + (b.ln() - a.ln()) * self.n()).exp() }
    fn k(&mut self, n: usize) -> usize { ((self.n() * n as f64) as usize).min(n - 1) }
}

fn turn(q: &mut R) -> Rigid { loop { let mut d = || Vector3::new(q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)); if let Ok(f) = Frame::new(Point3::ORIGIN, d(), d()) { return Rigid::from_frame(&f); } } }
fn made(q: &mut R, w: f64) -> Option<(Body, String)> {
    let i = Rigid::IDENTITY; let r = q.l(0.6 * w, 2000.0 * w).min(200.0); let k = q.k(5);
    let (s, at) = match k {
        0 => (primitive::cylinder(OpKey(1), r, 6.0 * w, &i), [r, 0.0, 3.0 * w]),
        1 => (primitive::sphere(OpKey(1), r, &i), [r * 0.6, 0.0, r * 0.8]),
        2 => (primitive::torus(OpKey(1), r, 0.3 * r, &i), [1.3 * r, 0.0, 0.0]),
        3 => { let h = r * q.u(0.5, 2.0); (primitive::cone(OpKey(1), r, h, &i), [r * 0.5, 0.0, h * 0.5]) }
        _ => (primitive::cylinder(OpKey(1), r, 6.0 * w, &i), [r * 0.8, r * 0.6, 3.0 * w]) };
    let s = s.ok()?.0; let d = [w, w * q.l(0.02, 1.0), w * q.l(0.02, 1.0)];
    let place = Rigid::translation(Vector3::new(at[0], at[1], at[2])).then_after(&turn(q)).then_after(&Rigid::translation(Vector3::new(-d[0] * q.n(), -d[1] * q.n(), -d[2] * q.n())));
    let b = primitive::block(OpKey(2), d[0], d[1], d[2], &place).ok()?.0; let op = if q.k(2) == 0 { BooleanOp::Intersect } else { BooleanOp::Subtract };
    let c = boolean(OpKey(9), op, &b, &[Tool { key: ToolKey(1), body: &s, place: i }]).ok()?.0; c.faces().next()?; Some((c, format!("k{k} r{r:.3e} w{w:.3e} {op:?}")))
}
fn pick(q: &mut R, b: &Body) -> Entity { match q.k(4) { 0 => Entity::Body, 1 | 2 => { let v: Vec<_> = b.faces().collect(); Entity::Face(v[q.k(v.len())]) } _ => { let v: Vec<_> = b.edges().collect(); Entity::Edge(v[q.k(v.len())]) } } }
fn pts(b: &Body, e: Entity, w: f64) -> Option<Vec<Point3>> {
    let m = tessellate(b, &MeshParams::new(w * 1e-4, 0.2)).ok()?; if !m.faults.is_empty() { return None; }
    let mut v: Vec<u32> = match e { Entity::Edge(x) => m.edges.iter().find(|p| p.edge == x)?.positions.to_vec(), _ => m.faces.iter().filter(|f| e == Entity::Body || e == Entity::Face(f.face)).flat_map(|f| m.triangles[f.triangles.start as usize..f.triangles.end as usize].iter().flatten().map(|&k| m.corners[k as usize].position).collect::<Vec<_>>()).collect() };
    v.sort(); v.dedup(); let n = v.len() / 900 + 1; Some(v.into_iter().step_by(n).map(|i| m.positions[i as usize]).collect())
}
#[test]
fn rvext() {
    let env = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap()); let (sh, secs) = (env("SHARD", 0), env("SECS", 50)); let t0 = std::time::Instant::now(); let (mut n, mut bad) = (0, 0);
    for i in 0..1_000_000u64 {
        if t0.elapsed().as_secs() >= secs { break; }
        let mut q = R((i * 5 + sh) * 7919 + 4129); let w = q.l(0.003, 0.5);
        let Some((mut a, mut ta)) = made(&mut q, w) else { continue };
        // Sometimes a round hole beside the middle: rims with no closed form.
        if q.k(2) == 0 { let c = a.vertex(a.vertices().next().unwrap()).unwrap().point; let at = Rigid::translation(c.to_vector()).then_after(&turn(&mut q)).then_after(&Rigid::translation(Vector3::new(w * q.u(-0.3, 0.3), w * q.u(-0.3, 0.3), -2.0 * w)));
            if let Ok((rod, _)) = primitive::cylinder(OpKey(3), w * q.u(0.05, 0.4), 4.0 * w, &at) { if let Ok(x) = boolean(OpKey(10), BooleanOp::Subtract, &a, &[Tool { key: ToolKey(2), body: &rod, place: Rigid::IDENTITY }]) { if x.0.faces().next().is_some() { a = x.0; ta += " bored"; } } } }
        let ea = pick(&mut q, &a); let c = a.vertex(a.vertices().next().unwrap()).unwrap().point;
        let pa = turn(&mut q).then_after(&Rigid::translation(Point3::ORIGIN - c));
        let Some(xa) = pts(&a, ea, w) else { continue };
        let d = loop { if let Some(d) = Vector3::new(q.u(-1.0, 1.0), q.u(-1.0, 1.0), q.u(-1.0, 1.0)).normalize() { break d; } };
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY); for x in &xa { let v = pa.apply_point(*x).to_vector().dot(d.get()); lo = lo.min(v); hi = hi.max(v); }
        let t = std::time::Instant::now(); let e = extent((&a, ea, &pa), d, &ExtentOptions::default()); let te = t.elapsed().as_secs_f64();
        let mut why = String::new(); let eps = 3e-8;
        let s = match &e { Ok(e) => { let (l, le, h, he) = (e.min.value(), e.min.bound(), e.max.value(), e.max.bound());
            if h + he < hi - eps { why += " HIGH-MISSED"; } if l - le > lo + eps { why += " LOW-MISSED"; }
            if (e.points[1].to_vector().dot(d.get()) - h).abs() > eps || (e.points[0].to_vector().dot(d.get()) - l).abs() > eps { why += " POINTS"; }
            format!("{l:.9e} {le:.2e} {h:.9e} {he:.2e}") } Err(x) => format!("ERR {x:?}") };
        n += 1; if !why.is_empty() { bad += 1; } println!("RVE {} | {s} | lo {lo:.6e} hi {hi:.6e} t {te:.3} |{why} | {ta} {ea:?}", i * 5 + sh);
    }
    println!("RVEND {n} bad {bad}");
}
