use rayon::prelude::*;
use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Curve2, Frame, Line2, Point2, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::{Derive, FaceRole, Name, OpKey, Role};
use ryukei::primitive;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use ryukei::topo::Body;
use std::f64::consts::PI;

type V = [f64; 3];
fn dot(a: V, b: V) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn add(a: V, b: V, k: f64) -> V { [a[0] + k * b[0], a[1] + k * b[1], a[2] + k * b[2]] }
fn cross(a: V, b: V) -> V { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn unit(a: V) -> V { let l = dot(a, a).sqrt(); [a[0] / l, a[1] / l, a[2] / l] }
fn hyp(a: f64, b: f64) -> f64 { (a * a + b * b).sqrt() }

#[derive(Clone, Debug)]
enum S { Block(V), Fillet(V, f64), Cyl(f64, f64), Frus(f64, f64, f64), Cone(f64, f64), Ball(f64), Ring(f64, f64), Prism(Vec<(f64, f64)>, f64) }
impl S {
    fn name(&self) -> &'static str { match self { S::Block(_) => "box", S::Fillet(..) => "fillet", S::Cyl(..) => "cyl", S::Frus(..) => "frustum", S::Cone(..) => "cone", S::Ball(_) => "ball", S::Ring(..) => "ring", S::Prism(p, _) => ["tri", "quad", "pent", "hex"][p.len() - 3] } }
    /// Positive inside, a true distance near the surface.
    fn f(&self, p: V) -> f64 {
        let slant = |r0: f64, r1: f64, h: f64| { let l = hyp(h, r0 - r1); (r0 + (r1 - r0) * p[2] / h - hyp(p[0], p[1])) * h / l };
        match self {
            S::Block(d) => (0..3).map(|i| p[i].min(d[i] - p[i])).fold(f64::INFINITY, f64::min),
            S::Fillet(d, r) => { let b = S::Block(*d).f(p); let (x, z) = (p[0] - (d[0] - r), p[2] - (d[2] - r)); if x > 0.0 && z > 0.0 { b.min(r - hyp(x, z)) } else { b } }
            S::Cyl(r, h) => (r - hyp(p[0], p[1])).min(p[2]).min(h - p[2]),
            S::Frus(a, b, h) => slant(*a, *b, *h).min(p[2]).min(h - p[2]),
            S::Cone(r, h) => slant(*r, 0.0, *h).min(p[2]),
            S::Ball(r) => r - dot(p, p).sqrt(),
            S::Ring(a, b) => b - hyp(hyp(p[0], p[1]) - a, p[2]),
            S::Prism(q, h) => { let n = q.len(); (0..n).map(|i| { let (a, b) = (q[i], q[(i + 1) % n]); let (dx, dy) = (b.0 - a.0, b.1 - a.1); (dx * (p[1] - a.1) - dy * (p[0] - a.0)) / hyp(dx, dy) }).fold(f64::INFINITY, f64::min).min(p[2]).min(h - p[2]) }
        }
    }
    fn body(&self, key: u128, at: &Rigid) -> Option<Body> {
        let k = OpKey(key);
        Some(match self {
            S::Block(d) => primitive::block(k, d[0], d[1], d[2], at).ok()?.0,
            S::Fillet(d, r) => {
                let b = primitive::block(k, d[0], d[1], d[2], at).ok()?.0;
                let mut f = [Name::derive(k, Role::Face(FaceRole::PlusX), &[]), Name::derive(k, Role::Face(FaceRole::PlusZ), &[])]; f.sort();
                blend(OpKey(key + 50), &b, &[EdgeBlend { edge: Name::derive(k, Role::Edge, &f), kind: BlendKind::Fillet { radius: *r } }]).ok()?.0
            }
            S::Cyl(r, h) => primitive::cylinder(k, *r, *h, at).ok()?.0,
            S::Frus(a, b, h) => primitive::frustum(k, *a, *b, *h, at).ok()?.0,
            S::Cone(r, h) => primitive::cone(k, *r, *h, at).ok()?.0,
            S::Ball(r) => primitive::sphere(k, *r, at).ok()?.0,
            S::Ring(a, b) => primitive::torus(k, *a, *b, at).ok()?.0,
            S::Prism(q, h) => {
                let n = q.len();
                let segments = (0..n).map(|i| { let (a, b) = (q[i], q[(i + 1) % n]); let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
                    Segment { key: SegmentKey(10 + i as u128), curve: Curve2::Line2(Line2::through(a, b).unwrap()), t0: 0.0, t1: a.distance(b) } }).collect();
                let p = ValidProfile::new(Profile { frame: Frame::WORLD, loops: vec![Loop { key: LoopKey(1), segments }] }).ok()?;
                extrude(k, &p, Vector3::new(0.0, 0.0, 1.0), 0.0, *h).ok()?.0
            }
        })
    }
}
struct G(u64);
impl G {
    fn n(&mut self, m: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 20) % m }
    fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n(1 << 40) as f64 / (1u64 << 40) as f64 }
    fn log(&mut self, a: f64, b: f64) -> f64 { self.u(a.ln(), b.ln()).exp() }
    fn dir(&mut self) -> V { loop { let v = [self.u(-1.0, 1.0), self.u(-1.0, 1.0), self.u(-1.0, 1.0)]; let l = dot(v, v); if l < 1.0 && l > 0.01 { return unit(v); } } }
}
fn rigid(z: V, x: V, o: V) -> Option<Rigid> { Some(Rigid::from_frame(&Frame::new(Point3::new(o[0], o[1], o[2]), Vector3::new(z[0], z[1], z[2]), Vector3::new(x[0], x[1], x[2])).ok()?)) }
fn ap(r: &Rigid, p: V) -> V { let q = r.apply_point(Point3::new(p[0], p[1], p[2])); [q.x, q.y, q.z] }
fn grad(f: &dyn Fn(V) -> f64, p: V) -> V { let h = 1e-6; let d = |i: usize| { let (mut a, mut b) = (p, p); a[i] += h; b[i] -= h; (f(a) - f(b)) / (2.0 * h) }; [d(0), d(1), d(2)] }
fn hash(b: &Body) -> u64 { format!("{b:?}").bytes().fold(0xcbf29ce484222325, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3)) }

fn one(seed: u64) -> Option<String> {
    let mut g = G(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1); for _ in 0..4 { g.n(2); }
    let r = g.log(3e-3, 5e-2);
    let a = match g.n(7) { 0 => S::Ball(r), 1 => S::Cyl(r, r * g.u(0.5, 3.0)), 2 => S::Cone(r, r * g.u(0.3, 3.0)), 3 => S::Ring(r, r * g.u(0.15, 0.6)), 4 => S::Block([r, r * g.u(0.5, 1.5), r * g.u(0.5, 1.5)]), 5 => S::Fillet([r, r * g.u(0.5, 1.5), r], r * g.u(0.1, 0.45)), _ => S::Frus(r, r * g.u(0.3, 0.9), r * g.u(0.3, 2.0)) };
    let mut t = || r * g.log(3e-3, 0.5);
    let (w, d, h) = (t(), t(), t());
    let b = match g.n(6) { 0 | 1 => S::Block([w, d, h]), 2 => S::Cyl(w, h), 3 => { let s = g.u(0.2, 0.9); if g.n(2) == 0 { S::Frus(w, w * s, h) } else { S::Frus(w * s, w, h) } },
        _ => { let n = 3 + g.n(4) as usize; let t0 = g.u(0.0, 1.0); S::Prism((0..n).map(|i| { let q = t0 + 2.0 * PI * i as f64 / n as f64; (w * q.cos(), w * q.sin() * (if n == 3 { 0.4 } else { 1.0 })) }).collect(), h) } };
    // The tool's edges to hold near A: a lid's rim, or one edge, and its way out.
    let line = |p: V, q: V| (0..=16).map(move |i| add(p, add(q, p, -1.0), i as f64 / 16.0));
    let lid: Vec<V> = match &b { S::Block(x) => vec![[0.0, 0.0, x[2]], [x[0], 0.0, x[2]], [x[0], x[1], x[2]], [0.0, x[1], x[2]]], S::Prism(q, h) => q.iter().map(|q| [q.0, q.1, *h]).collect(),
        S::Cyl(r, h) | S::Frus(_, r, h) => (0..48).map(|i| { let q = i as f64 * PI / 24.0; [r * q.cos(), r * q.sin(), *h] }).collect(), _ => unreachable!() };
    let round = lid.len() == 48; let which = if round { 0 } else { g.n(3) };
    let (feat, out): (Vec<V>, V) = match which {
        0 => ((0..lid.len()).flat_map(|i| line(lid[i], lid[(i + 1) % lid.len()])).filter(|_| true).collect::<Vec<_>>(), [0.0, 0.0, 1.0]),
        1 => { let (p, q) = (lid[0], lid[1]); let e = unit(add(q, p, -1.0)); let side = cross(e, [0.0, 0.0, 1.0]); (line(p, q).collect(), unit(add(side, [0.0, 0.0, 1.0], 1.0))) }
        _ => { let p = lid[1]; let c = add(unit(add(lid[0], p, -1.0)), unit(add(lid[2 % lid.len()], p, -1.0)), 1.0); (line(p, [p[0], p[1], 0.0]).collect(), unit(add([0.0; 3], c, -1.0))) }
    };
    let feat: Vec<V> = if round { lid.clone() } else { feat };
    let pose_a = if g.n(3) == 0 { Rigid::IDENTITY } else { rigid(g.dir(), g.dir(), [g.u(-0.05, 0.05), g.u(-0.05, 0.05), g.u(-0.05, 0.05)])? };
    let inv_a = pose_a.inverse(); let fa = move |p: V| 0.0 + { a.f(ap(&inv_a, p)) };
    let fa: &dyn Fn(V) -> f64 = &fa;
    // a was moved: build it again from the same numbers
    let mut g2 = G(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1); for _ in 0..4 { g2.n(2); }
    let r = g2.log(3e-3, 5e-2);
    let a = match g2.n(7) { 0 => S::Ball(r), 1 => S::Cyl(r, r * g2.u(0.5, 3.0)), 2 => S::Cone(r, r * g2.u(0.3, 3.0)), 3 => S::Ring(r, r * g2.u(0.15, 0.6)), 4 => S::Block([r, r * g2.u(0.5, 1.5), r * g2.u(0.5, 1.5)]), 5 => S::Fillet([r, r * g2.u(0.5, 1.5), r], r * g2.u(0.1, 0.45)), _ => S::Frus(r, r * g2.u(0.3, 0.9), r * g2.u(0.3, 2.0)) };
    // A place on A, and its normal.
    let mut x = ap(&pose_a, add([r * 0.2; 3], g.dir(), 1.2 * r));
    for _ in 0..60 { let n = grad(fa, x); let l = dot(n, n); if l < 0.01 { return None; } x = add(x, n, -fa(x) / l); }
    if fa(x).abs() > 1e-9 { return None; }
    let n = unit(add([0.0; 3], grad(fa, x), -1.0));
    let axis = { let (o, z) = (ap(&pose_a, [0.0; 3]), ap(&pose_a, [0.0, 0.0, 1.0])); add(z, o, -1.0) };
    let tilt = [0.0, 0.0, 1e-7, 1e-5, 1e-3, 0.2][g.n(6) as usize]; let toward = unit(add(n, g.dir(), tilt));
    let hint = if g.n(2) == 0 && cross(axis, n).iter().any(|v| v.abs() > 1e-3) { axis } else { g.dir() };
    // Turns the tool's `out` to `toward`: frames about each.
    let pick = if out[0].abs() < 0.5 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let turn = rigid(toward, hint, [0.0; 3])?.then_after(&rigid(out, pick, [0.0; 3])?.inverse());
    let c = add([0.0; 3], feat.iter().fold([0.0; 3], |s, p| add(s, *p, 1.0)), 1.0 / feat.len() as f64);
    let c0 = ap(&turn, c);
    let size = if g.n(8) == 0 { 0.0 } else { g.log(5e-9, 1.2e-6) }; let delta = if g.n(4) == 0 { -size } else { size };
    let most = g.n(3) != 0;
    let edge = |t: f64| { let v = feat.iter().map(|p| -fa(add(add(add(ap(&turn, *p), c0, -1.0), x, 1.0), n, t))); if most { v.fold(f64::NEG_INFINITY, f64::max) } else { v.fold(f64::INFINITY, f64::min) } };
    let (mut lo, mut hi) = (-0.3 * r, 0.3 * r); if edge(lo) > delta || edge(hi) < delta { return None; }
    for _ in 0..70 { let m = (lo + hi) / 2.0; if edge(m) > delta { hi = m } else { lo = m } }
    let shift = add(add(x, n, lo), c0, -1.0);
    let place = Rigid::translation(Vector3::new(shift[0], shift[1], shift[2])).then_after(&turn);
    let inv = place.inverse(); let fb = |p: V| b.f(ap(&inv, p));
    let (ba, bb) = (a.body(1, &pose_a)?, b.body(2, &Rigid::IDENTITY)?);
    let world: Vec<V> = feat.iter().map(|p| ap(&place, *p)).collect();
    let mut pts: Vec<V> = vec![]; // clear of both surfaces by 30 nm
    for i in 0..900 {
        let s = world[g.n(world.len() as u64) as usize];
        let mut p = match i % 3 { 0 => { let k = g.log(1e-7, 3e-6); add(s, g.dir(), k) } 1 => { let k = g.log(1e-6, 1e-4); add(s, g.dir(), k) }
            _ => { let (q, z) = (world[g.n(world.len() as u64) as usize], world[g.n(world.len() as u64) as usize]); let (u, v) = (g.u(0.0, 1.0), g.u(0.0, 1.0)); add(add(s, add(q, s, -1.0), u * 0.999), add(z, s, -1.0), v * (1.0 - u)) } };
        if i % 3 != 0 && g.n(3) != 0 { for _ in 0..8 { let n = grad(fa, p); let l = dot(n, n); if l < 0.01 { break; } p = add(p, n, -fa(p) / l); } let n = grad(fa, p); let k = g.log(3e-8, 2e-6); p = add(p, n, if g.n(2) == 0 { k } else { -k }); }
        if fa(p).abs() > 3e-8 && fb(p).abs() > 3e-8 { pts.push(p); }
    }
    let mut s = String::new();
    for (name, op) in [("I", BooleanOp::Intersect), ("S", BooleanOp::Subtract), ("U", BooleanOp::Unite)] {
        let t0 = std::time::Instant::now();
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| boolean(OpKey(100), op, &ba, &[Tool { key: ToolKey(1), body: &bb, place }])));
        let ms = t0.elapsed().as_millis();
        s += &format!("R {seed} {name} {}/{}/{which} d{:.0}{} t{tilt} {ms}ms ", a.name(), b.name(), delta * 1e9, if most { "max" } else { "min" });
        match got {
            Err(_) => s += "PANIC\n",
            Ok(Err(e)) => s += &format!("ERR {}\n", format!("{e:?}").replace(' ', "").chars().take(70).collect::<String>()),
            Ok(Ok((body, _))) => {
                let (mut wrong, mut asked, mut deep) = (0, 0, 0f64); let mut at = [0.0; 3];
                for p in &pts { let (x, y) = (fa(*p), fb(*p)); let want = match name { "I" => x > 0.0 && y > 0.0, "S" => x > 0.0 && y < 0.0, _ => x > 0.0 || y > 0.0 };
                    let inn = match point_in_body(&body, Point3::new(p[0], p[1], p[2])) { Ok(Inclusion::Inside) => true, Ok(Inclusion::Outside) => false, _ => continue };
                    asked += 1; if inn != want { wrong += 1; let d = x.abs().min(y.abs()); if d > deep { deep = d; at = *p; } } }
                let bad = check(&body).len() + check_intersections(&body).len();
                s += &format!("OK {:016x} f{} bad{bad} wrong {wrong} of {asked} deep {:.0} at {at:?}\n", hash(&body), body.faces().count(), deep * 1e9);
            }
        }
    }
    Some(s)
}
#[test]
fn rv_lost() {
    std::panic::set_hook(Box::new(|_| {}));
    let v = |k: &str, d: u64| std::env::var(k).map_or(d, |v| v.parse().unwrap());
    let (from, secs, t0) = (v("RV_FROM", 0), v("RV_SECS", 600), std::time::Instant::now());
    for c in 0..10_000u64 {
        let r: Vec<String> = (0..200).into_par_iter().filter_map(|i| std::panic::catch_unwind(|| one(from + c * 200 + i)).unwrap_or_else(|_| Some(format!("X {} probe panicked\n", from + c * 200 + i)))).collect();
        print!("{}", r.concat()); if t0.elapsed().as_secs() > secs { break; }
    }
}
