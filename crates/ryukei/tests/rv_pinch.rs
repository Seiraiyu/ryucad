//! Scratch: review probe, not for merging. A cylinder and a box whose edge
//! comes within a hair of the wall, points judged by arithmetic.
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;
use std::collections::BTreeMap;
type V = [f64; 3];
struct R(u64);
impl R {
    fn n(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn r(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n() }
}
fn dot(a: V, b: V) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V, b: V) -> V { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn lin(a: V, s: f64, b: V, t: f64) -> V { [a[0] * s + b[0] * t, a[1] * s + b[1] * t, a[2] * s + b[2] * t] }
fn unit(a: V) -> V { let l = dot(a, a).sqrt(); [a[0] / l, a[1] / l, a[2] / l] }
fn p3(a: V) -> Point3 { Point3::new(a[0], a[1], a[2]) }
fn v3(a: V) -> Vector3 { Vector3::new(a[0], a[1], a[2]) }

fn one(seed: u64) -> (Vec<String>, BTreeMap<&'static str, u32>) {
    let mut g = R(seed.wrapping_mul(7919));
    let mut n: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut out = vec![];
    let (r, h) = (g.r(0.005, 0.08), g.r(0.02, 0.2));
    // The box's near edge runs along d, nearest the axis at `at`.
    let mut d;
    loop { d = unit([g.r(-1., 1.), g.r(-1., 1.), g.r(-1., 1.)]); if d[2].abs() < 0.98 { break; } }
    let nn = unit(cross([0., 0., 1.], d));
    let w = cross(d, nn);
    let delta = 10f64.powf(g.r(-11., -6.)) * if g.n() < 0.5 { -1. } else { 1. };
    let (a, b, c) = (g.r(0.1, 0.9) * r, g.r(0.05, 0.6) * r, g.r(0.05, 0.6) * r);
    let phi = g.r(0.1, 1.47);
    let out_side = g.n() < 0.3; // the box outside the wall, its edge at it
    let s = if out_side { 1. } else { -1. };
    let u = lin(nn, s * phi.cos(), w, phi.sin());
    let z = cross(d, u);
    // z leans the same way as u when the turn is that way round.
    let (u, z) = if dot(z, nn) * s > 0. { (u, z) } else { let u = lin(nn, s * phi.cos(), w, -phi.sin()); (u, cross(d, u)) };
    let zc = g.r(-0.25, 0.25) * h;
    let f = g.r(0.2, 0.8);
    let corner = lin(lin(nn, r + delta, [0., 0., 1.], zc), 1., d, -f * a);
    let op = if g.n() < 0.6 { BooleanOp::Unite } else { BooleanOp::Subtract };
    let cyl = primitive::cylinder(OpKey(1), r, h, &Rigid::translation(Vector3::new(0., 0., -h / 2.))).unwrap().0;
    let blk = primitive::block(OpKey(10), a, b, c, &Rigid::IDENTITY).unwrap().0;
    let place = Rigid::from_frame(&Frame::new(p3(corner), v3(z), v3(d)).unwrap());
    let tool = [Tool { key: ToolKey(1), body: &blk, place }];
    let body = match boolean(OpKey(100), op, &cyl, &tool) {
        Ok(x) => x.0,
        Err(e) => { *n.entry("first cut refused").or_default() += 1; out.push(format!("{seed} first {}", format!("{e:?}").chars().take(60).collect::<String>())); return (out, n); }
    };
    *n.entry("bodies").or_default() += 1;
    let faces = body.faces().count();
    // Signed depth inside each: positive inside.
    let truth = |p: V| -> Option<(bool, f64)> {
        let dc = (r - (p[0] * p[0] + p[1] * p[1]).sqrt()).min(h / 2. - p[2].abs());
        let q = lin(p, 1., corner, -1.);
        let (x, y, zz) = (dot(q, d), dot(q, u), dot(q, z));
        let db = x.min(a - x).min(y).min(b - y).min(zz).min(c - zz);
        // Each surface apart, so that a point near any is left out.
        let m = dc.abs().min(db.abs());
        (m > 2e-5).then(|| (if op == BooleanOp::Unite { dc > 0. || db > 0. } else { dc > 0. && db < 0. }, m))
    };
    let mid = lin(nn, r, [0., 0., 1.], zc);
    for k in 0..60 {
        let p = match k % 3 {
            0 => [g.r(-r, r), g.r(-r, r), g.r(-h / 2., h / 2.)],
            1 => { let q = r * 0.3; [mid[0] + g.r(-q, q), mid[1] + g.r(-q, q), mid[2] + g.r(-q, q)] }
            // Across the axis from the pinch, so that rays that leave by it count.
            _ => { let t = g.r(0., 1.9); let m = lin(mid, 1., nn, -t * r); [m[0] + g.r(-1e-4, 1e-4), m[1] + g.r(-1e-4, 1e-4), m[2] + g.r(-1e-4, 1e-4)] }
        };
        let Some((inside, m)) = truth(p) else { continue };
        let got = point_in_body(&body, p3(p));
        if format!("{got:?}") != format!("{:?}", point_in_body(&body, p3(p))) { *n.entry("TWO ANSWERS").or_default() += 1; out.push(format!("{seed} {k} two answers")); }
        let want = if inside { Inclusion::Inside } else { Inclusion::Outside };
        match got {
            Ok(x) if x == want => *n.entry("points right").or_default() += 1,
            Ok(x) => { *n.entry("points WRONG").or_default() += 1; out.push(format!("{seed} {k} wrong {x:?} margin {m:.2e}")); }
            Err(_) => { *n.entry("points refused").or_default() += 1; out.push(format!("{seed} {k} refused")); }
        }
        if inside && m > 1.2e-4 && k % 6 < 3 {
            let ball = primitive::sphere(OpKey(60), 5e-5, &Rigid::IDENTITY).unwrap().0;
            let t = [Tool { key: ToolKey(1), body: &ball, place: Rigid::translation(v3(p)) }];
            match boolean(OpKey(200), BooleanOp::Subtract, &body, &t) {
                Ok(x) if x.0.faces().count() == faces + 1 => *n.entry("balls right").or_default() += 1,
                Ok(_) => { *n.entry("balls LOST").or_default() += 1; out.push(format!("{seed} {k} ball lost")); }
                Err(_) => { *n.entry("balls refused").or_default() += 1; out.push(format!("{seed} {k} ball refused")); }
            }
        }
    }
    (out, n)
}

#[test]
fn rv_pinch() {
    let want: u64 = std::env::var("RV_N").map_or(4000, |v| v.parse().unwrap());
    let next = std::sync::atomic::AtomicU64::new(0);
    let all = std::sync::Mutex::new((BTreeMap::<u64, Vec<String>>::new(), BTreeMap::<&'static str, u32>::new()));
    std::thread::scope(|s| for _ in 0..std::thread::available_parallelism().unwrap().get() {
        s.spawn(|| loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if i >= want { break; }
            let (o, n) = std::panic::catch_unwind(|| one(i)).unwrap_or_else(|_| (vec![format!("{i} PANIC")], BTreeMap::from([("PANICS", 1)])));
            let mut a = all.lock().unwrap();
            if !o.is_empty() { a.0.insert(i, o); }
            for (k, v) in n { *a.1.entry(k).or_default() += v; }
        });
    });
    let a = all.into_inner().unwrap();
    for l in a.0.values().flatten() { println!("RVL {l}"); }
    for (k, v) in a.1 { println!("RVN {k}: {v}"); }
}
