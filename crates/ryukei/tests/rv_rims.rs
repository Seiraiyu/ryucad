#![allow(dead_code, unused_imports)]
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

const MM: f64 = 1e-3;
/// Radius at z = 0 of a round shape whose own origin is at z = z0, and its slope there.
fn one(seed: u64) -> Option<String> {
    let mut g = G(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1); for _ in 0..4 { g.n(2); }
    let plate = S::Block([30.0 * MM, 30.0 * MM, 4.0 * MM]); let pa = Rigid::translation(Vector3::new(-15.0 * MM, -15.0 * MM, -4.0 * MM));
    let rr = if g.n(2) == 0 { [1.0, 2.0, 3.0, 4.0][g.n(4) as usize] * MM } else { g.u(0.8, 5.0) * MM };
    let up = |z: f64, spin: f64| Rigid::translation(Vector3::new(0.0, 0.0, z)).then_after(&Rigid::rotation(ryukei::geom::UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(), spin));
    let hs = [0.0, 1.0, g.u(0.0, 6.0)][g.n(3) as usize];
    let (hole, ph, hn) = match g.n(5) {
        0 => (S::Cyl(rr, 8.0 * MM), up(-6.0 * MM, hs), "cyl"),
        1 | 2 => { let k = [0.25, -0.25, 1.0, 0.0625][g.n(4) as usize]; let (lo, hi) = (rr - k * 2.0 * MM, rr + k * 2.0 * MM); if lo < 0.2 * MM || hi < 0.2 * MM { return None; } (S::Frus(lo, hi, 4.0 * MM), up(-2.0 * MM, hs), "cone") }
        3 => { let c = g.u(-1.5, 1.5) * MM; (S::Ball(hyp(rr, c)), up(c, hs), "ball") }
        _ => { let b = g.u(0.3, 1.5) * MM; let c = g.u(-0.6, 0.6) * b; let a = rr - hyp(b, 0.0).powi(2).max(0.0).sqrt() * (1.0 - (c / b).powi(2)).sqrt(); if a < b * 1.1 { return None; } (S::Ring(a, b), up(c, hs), "ring") }
    };
    let gap = { let k = match g.n(6) { 0 => 0.0, 1 => g.log(1e-10, 1e-8), 2 | 3 => g.log(3e-9, 1.2e-7), _ => g.log(3e-8, 2e-6) }; if g.n(2) == 0 { k } else { -k } };
    let way = [0.0, PI / 2.0, 1.1, 2.6, g.u(0.0, 6.28)][g.n(5) as usize];
    let foot = [0.0, 0.0, -1.0 * MM, -4.0 * MM, -5.0 * MM, { let k = g.log(5e-9, 2e-7); if g.n(2) == 0 { k } else { -k } }][g.n(6) as usize]; let top = [1.0, 2.0][g.n(2) as usize] * MM; let h = top - foot;
    let r = [0.3, 0.5, 0.7, g.u(0.1, 1.5)][g.n(4) as usize] * MM; let inner = g.n(3) != 0; if inner && r >= rr { return None; }
    let ts = [0.0, way, way + PI, 1.0][g.n(4) as usize];
    let (tool, oz, rt, tn) = match g.n(6) {
        0..=2 => (S::Cyl(r, h), foot, r, "cyl"),
        3 => { let k = [0.25, -0.25, 1.0][g.n(3) as usize]; let (lo, hi) = (r + k * foot, r + k * top); if lo < 0.05 * MM || hi < 0.05 * MM { return None; } (S::Frus(lo, hi, h), foot, r, "cone") }
        4 => { let c = g.u(-0.9, 0.9) * r; (S::Ball(hyp(r, c)), c, r, "ball") }
        _ => (S::Block([2.0 * r, 2.0 * r, h]), foot, r, "box"),
    };
    let out = if inner { rr - rt + gap } else { rr + rt + gap };
    let (cx, cy) = (out * way.cos(), out * way.sin());
    let z = ryukei::geom::UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let spin = if tn == "box" { way } else { ts };
    let mut place = Rigid::translation(Vector3::new(cx, cy, oz)).then_after(&Rigid::rotation(z, spin));
    if tn == "box" { place = place.then_after(&Rigid::translation(Vector3::new(-rt, -rt, 0.0))); }
    if g.n(6) == 0 { let t = [1e-8, 1e-6, 1e-4][g.n(3) as usize]; let (ax, az) = (g.dir(), [0.0, 0.0, 1.0]); let _ = az; if let Some(q) = rigid([t * ax[0], t * ax[1], 1.0], [1.0, 0.0, 0.0], [0.0; 3]) { place = place.then_after(&q); } }
    let (ip, ih, it) = (pa.inverse(), ph.inverse(), place.inverse());
    let fa = |p: V| plate.f(ap(&ip, p)).min(-hole.f(ap(&ih, p))); let fb = |p: V| tool.f(ap(&it, p));
    let (b0, b1, bt) = (plate.body(1, &pa)?, hole.body(2, &ph)?, tool.body(3, &Rigid::IDENTITY)?);
    let ba = match boolean(OpKey(90), BooleanOp::Subtract, &b0, &[Tool { key: ToolKey(1), body: &b1, place: Rigid::IDENTITY }]) { Ok((b, _)) => b, Err(_) => return None };
    let t = [rr * way.cos(), rr * way.sin(), 0.0]; let mut pts: Vec<V> = vec![];
    for i in 0..600 { let k = if i % 4 == 0 { g.log(1e-4, 5e-3) } else { g.log(1e-7, 2e-4) }; let mut p = add(t, g.dir(), k);
        if i % 2 == 0 { let f: &dyn Fn(V) -> f64 = if g.n(2) == 0 { &fa } else { &fb }; for _ in 0..4 { let n = grad(f, p); let l = dot(n, n); if l < 0.01 { break; } p = add(p, n, -f(p) / l); } let n = grad(f, p); let k = g.log(4e-8, 1e-6); p = add(p, n, if g.n(2) == 0 { k } else { -k }); }
        if fa(p).abs() > 3e-8 && fb(p).abs() > 3e-8 { pts.push(p); } }
    let mut s = String::new();
    for (name, op) in [("I", BooleanOp::Intersect), ("S", BooleanOp::Subtract), ("U", BooleanOp::Unite)] {
        let t0 = std::time::Instant::now();
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| boolean(OpKey(100), op, &ba, &[Tool { key: ToolKey(1), body: &bt, place }])));
        let ms = t0.elapsed().as_millis();
        s += &format!("R {seed} {name} {hn}-{}/{tn}/{} d{:.2} f{:.0} {ms}ms ", hole.name(), if inner { "in" } else { "out" }, gap * 1e9, foot * 1e9);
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
fn rv_rims() {
    std::panic::set_hook(Box::new(|_| {}));
    let v = |k: &str, d: u64| std::env::var(k).map_or(d, |v| v.parse().unwrap());
    let (from, secs, t0) = (v("RV_FROM", 0), v("RV_SECS", 600), std::time::Instant::now());
    for c in 0..10_000u64 {
        let r: Vec<String> = (0..200).into_par_iter().filter_map(|i| std::panic::catch_unwind(|| one(from + c * 200 + i)).unwrap_or_else(|_| Some(format!("X {} probe panicked\n", from + c * 200 + i)))).collect();
        print!("{}", r.concat()); if t0.elapsed().as_secs() > secs { break; }
    }
}
