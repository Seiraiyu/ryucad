#![allow(dead_code)]
use rayon::prelude::*;
use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use std::f64::consts::PI;
const MM: f64 = 1e-3;
// A disk tool: centre, radius at z=0, slope (radius per height), z0..z1, add or cut
#[derive(Clone, Copy, Debug)]
struct D { x: f64, y: f64, r: f64, k: f64, z0: f64, z1: f64, add: bool, spin: f64 }
impl D {
    // signed: negative inside; rough distance
    fn s(&self, p: [f64; 3]) -> f64 {
        let q = ((p[0] - self.x).powi(2) + (p[1] - self.y).powi(2)).sqrt();
        (q - (self.r + self.k * p[2])).max(self.z0 - p[2]).max(p[2] - self.z1)
    }
    fn near(&self, p: [f64; 3]) -> bool {
        let q = ((p[0] - self.x).powi(2) + (p[1] - self.y).powi(2)).sqrt();
        [q - (self.r + self.k * p[2]), self.z0 - p[2], p[2] - self.z1].iter().any(|v| v.abs() < 1e-6)
    }
    fn body(&self, key: u128) -> Body {
        let spin = Rigid::rotation(UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(), self.spin);
        let at = Rigid::translation(Vector3::new(self.x, self.y, self.z0)).then_after(&spin);
        let h = self.z1 - self.z0;
        if self.k == 0.0 { primitive::cylinder(OpKey(key), self.r, h, &at).unwrap().0 }
        else { primitive::frustum(OpKey(key), self.r + self.k * self.z0, self.r + self.k * self.z1, h, &at).unwrap().0 }
    }
}
fn hash(b: &Body) -> u64 { format!("{b:?}").bytes().fold(0xcbf29ce484222325, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3)) }
fn one(seed: u64) -> String {
    let mut x = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1;
    let mut n = |m: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; ((x >> 20) % m as u64) as usize };
    let round = n(4) == 0;
    let plate = D { x: 0.0, y: 0.0, r: 12.0 * MM, k: 0.0, z0: -4.0 * MM, z1: 0.0, add: true, spin: 0.0 };
    let side = 24.0 * MM;
    let mut cur = if round { plate.body(1) } else {
        primitive::block(OpKey(1), side, side, 4.0 * MM, &Rigid::translation(Vector3::new(-side / 2.0, -side / 2.0, -4.0 * MM))).unwrap().0 };
    let in_plate = |p: [f64; 3]| if round { plate.s(p) < 0.0 } else { p[0].abs() < side / 2.0 && p[1].abs() < side / 2.0 && p[2] > -4.0 * MM && p[2] < 0.0 };
    let near_plate = |p: [f64; 3]| if round { plate.near(p) } else { [p[0].abs() - side / 2.0, p[1].abs() - side / 2.0, p[2], p[2] + 4.0 * MM].iter().any(|v| v.abs() < 1e-6) };
    let mut ds: Vec<D> = vec![];
    let mut out = format!("{seed}");
    let mut touch: Vec<[f64; 2]> = vec![];
    for step in 0..(2 + n(4)) {
        let r = [0.5, 1.0, 1.5, 2.0, 3.0][n(5)] * MM;
        let k = if std::env::var("RV_K").is_ok() { [0.0, 0.0, 0.0, 0.0625, -0.0625][n(5)] } else { 0.0 };
        let add = n(2) == 0;
        let (down, up) = ([0.0, 1.0, 2.0, 4.0, 5.0][n(5)] * MM, [0.0, 1.0, 2.0][n(3)] * MM);
        let (down, up) = if down + up == 0.0 { (MM, MM) } else { (down, up) };
        let (mut cx, mut cy, mut ta) = (0.0, 0.0, 0.0);
        if let Some(b) = (!ds.is_empty()).then(|| ds[n(ds.len())]) {
            let q = n(4); let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][q];
            let inner = n(3) == 0 && b.r != r;
            let gap = [0.0, 0.0, 0.0, 0.0, 1e-9, -1e-9, 3e-6][n(7)];
            let d = if inner { b.r - r } else { b.r + r + gap };
            cx = b.x + c * d; cy = b.y + s * d;
            ta = q as f64 * PI / 2.0 + if inner && b.r > r { 0.0 } else { PI };
            touch.push([b.x + c * b.r, b.y + s * b.r]);
        }
        let spin = [ta, ta, ta, 0.0, 1.0][n(5)];
        let d = D { x: cx, y: cy, r, k, z0: -down, z1: up, add, spin };
        let tool = d.body(10 + step as u128);
        let op = if add { BooleanOp::Unite } else { BooleanOp::Subtract };
        if std::env::var("RV_V").is_ok() { eprintln!("V {step} {d:?}"); }
        match boolean(OpKey(100 + step as u128), op, &cur, &[Tool { key: ToolKey(1), body: &tool, place: Rigid::IDENTITY }]) {
            Ok((b, _)) => {
                let bad = check(&b).len(); let bi = check_intersections(&b).len();
                ds.push(d); cur = b;
                let mut wrong = 0; let mut asked = 0; let mut fail = 0;
                for i in 0..60 {
                    let m = 1 << 20; let u = |v: usize| v as f64 / m as f64 * 2.0 - 1.0;
                    let (a, b2, c) = (u(n(m)), u(n(m)), u(n(m)));
                    let p = if i % 2 == 0 && !touch.is_empty() { let t = touch[n(touch.len())]; let w = [1.0, 0.1, 0.01][n(3)] * MM; [t[0] + a * w, t[1] + b2 * w, if n(2) == 0 { c * w } else { c * 5.0 * MM }] } else { [a * 8.0 * MM, b2 * 8.0 * MM, c * 5.0 * MM] };
                    if near_plate(p) || ds.iter().any(|d| d.near(p)) { continue; }
                    let mut want = in_plate(p);
                    for d in &ds { if d.s(p) < 0.0 { want = d.add } }
                    asked += 1;
                    match point_in_body(&cur, Point3::new(p[0], p[1], p[2])) {
                        Ok(Inclusion::Inside) => if !want { wrong += 1 }, Ok(Inclusion::Outside) => if want { wrong += 1 }, _ => fail += 1 }
                }
                out += &format!(" ok:{:016x}", hash(&cur));
                if bad + bi + wrong > 0 || fail * 4 > asked { out += &format!(" BAD[check {bad} inter {bi} wrong {wrong}/{asked} fail {fail} step {step} {ds:?}]"); return out; }
            }
            Err(e) => { let t = format!("{e:?}"); out += &format!(" no:{}", t.split(|c: char| c == '{').next().unwrap().trim().replace(' ', "")); if t.contains("Inconsistent") { out += &format!("<{:?} on {:?}>", d, ds.len()); } }
        }
    }
    out
}

/// Every disk touches the one line at the origin, its seam mostly there; 1-3 tools at once.
fn many(seed: u64) -> String {
    let mut x = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1;
    let mut n = |m: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; ((x >> 20) % m as u64) as usize };
    let side = 24.0 * MM;
    let mut cur = primitive::block(OpKey(1), side, side, 4.0 * MM, &Rigid::translation(Vector3::new(-side / 2.0, -side / 2.0, -4.0 * MM))).unwrap().0;
    let inp = |p: [f64; 3]| p[0].abs() < side / 2.0 && p[1].abs() < side / 2.0 && p[2] > -4.0 * MM && p[2] < 0.0;
    let mut ds: Vec<D> = vec![];
    let mut out = format!("{seed}");
    for step in 0..(1 + n(4)) {
        let add = n(2) == 0;
        let g: Vec<D> = (0..1 + n(3)).map(|_| {
            let r = [0.5, 1.0, 1.5, 2.0, 3.0][n(5)] * MM;
            let q = n(5); let (c, s, a) = [(1.0, 0.0, 0.0), (1.0, 0.0, 0.0), (-1.0, 0.0, PI), (-1.0, 0.0, PI), (0.0, 1.0, PI / 2.0)][q];
            let (down, up) = ([0.0, 1.0, 2.0, 4.0, 5.0][n(5)] * MM, [0.0, 1.0, 2.0][n(3)] * MM);
            let (down, up) = if down + up == 0.0 { (MM, MM) } else { (down, up) };
            D { x: c * r, y: s * r, r, k: 0.0, z0: -down, z1: up, add, spin: if n(5) == 0 { 1.0 } else { a + PI } }
        }).collect();
        if std::env::var("RV_V").is_ok() { eprintln!("V {step} {g:?}"); }
        let b: Vec<Body> = g.iter().enumerate().map(|(i, d)| d.body((10 * (step + 1) + i) as u128)).collect();
        let t: Vec<Tool> = b.iter().enumerate().map(|(i, body)| Tool { key: ToolKey(i as u128 + 1), body, place: Rigid::IDENTITY }).collect();
        match boolean(OpKey(100 + step as u128), if add { BooleanOp::Unite } else { BooleanOp::Subtract }, &cur, &t) {
            Ok((b, _)) => {
                cur = b; ds.extend(&g);
                let (bad, bi) = (check(&cur).len(), check_intersections(&cur).len());
                let (mut wrong, mut asked, mut fail) = (0, 0, 0);
                for _ in 0..80 {
                    let m = 1 << 20; let u = |v: usize| v as f64 / m as f64 * 2.0 - 1.0;
                    let (a, b2, c) = (u(n(m)), u(n(m)), u(n(m)));
                    let w = [6.0, 1.0, 0.1, 0.01][n(4)] * MM;
                    let p = [a * w, b2 * w, if n(2) == 0 { c * w } else { c * 5.0 * MM }];
                    if p[2].abs() < 1e-6 || (p[2] + 4.0 * MM).abs() < 1e-6 || ds.iter().any(|d| d.near(p)) { continue; }
                    let mut want = inp(p);
                    for d in &ds { if d.s(p) < 0.0 { want = d.add } }
                    asked += 1;
                    match point_in_body(&cur, Point3::new(p[0], p[1], p[2])) {
                        Ok(Inclusion::Inside) => if !want { wrong += 1 }, Ok(Inclusion::Outside) => if want { wrong += 1 }, _ => fail += 1 }
                }
                out += &format!(" ok:{:016x}", hash(&cur));
                if bad + bi + wrong > 0 || fail * 4 > asked { out += &format!(" BAD[check {bad} inter {bi} wrong {wrong}/{asked} fail {fail} step {step} {ds:?}]"); return out; }
            }
            Err(e) => { let t = format!("{e:?}"); out += &format!(" no:{}", t.split(|c: char| c == '{').next().unwrap().trim().replace(' ', "")); }
        }
    }
    out + &after(seed, &cur, &ds)
}

/// What is done next to a finished chain: drills over the shared point, a slab cut through it, blends of edges beside it.
fn after(seed: u64, cur: &Body, ds: &[D]) -> String {
    let mut x = seed.wrapping_mul(0xd1342543de82ef95) | 1;
    let mut n = |m: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; ((x >> 20) % m as u64) as usize };
    let side = 24.0 * MM; let inp = |p: [f64; 3]| p[0].abs() < side / 2.0 && p[1].abs() < side / 2.0 && p[2] > -4.0 * MM && p[2] < 0.0;
    let mut out = String::new();
    for i in 0..3 {
        let d = D { x: (n(2001) as f64 / 1000.0 - 1.0) * MM, y: (n(2001) as f64 / 1000.0 - 1.0) * MM, r: (0.2 + n(1300) as f64 / 1000.0) * MM, k: 0.0, z0: -5.0 * MM, z1: 3.0 * MM, add: false, spin: 0.7 };
        let slab = [0.0, 0.0, 0.3 * MM][n(3)];
        let inb = |p: [f64; 3]| if i < 2 { d.s(p) < 0.0 } else { p[0] > slab && p[0] < 20.0 * MM && p[1].abs() < 20.0 * MM && p[2].abs() < 20.0 * MM };
        let tool = if i < 2 { d.body(900) } else { primitive::block(OpKey(900), 20.0 * MM - slab, 40.0 * MM, 40.0 * MM, &Rigid::translation(Vector3::new(slab, -20.0 * MM, -20.0 * MM))).unwrap().0 };
        let op = if i == 1 { BooleanOp::Unite } else { BooleanOp::Subtract };
        match std::panic::catch_unwind(|| boolean(OpKey(901), op, cur, &[Tool { key: ToolKey(1), body: &tool, place: Rigid::IDENTITY }])) {
            Err(_) => out += &format!(" a{i}:PANIC"),
            Ok(Err(e)) => { let t = format!("{e:?}"); out += &format!(" a{i}:no:{}", t.split(|c: char| c == '{').next().unwrap().trim().replace(' ', "")); }
            Ok(Ok((b, _))) => {
                let bad = check(&b).len() + check_intersections(&b).len(); let (mut wrong, mut asked) = (0, 0);
                for _ in 0..80 { let m = 1 << 20; let u = |v: usize| v as f64 / m as f64 * 2.0 - 1.0; let (a, b2, c) = (u(n(m)), u(n(m)), u(n(m))); let w = [6.0, 1.0, 0.1][n(3)] * MM; let p = [a * w, b2 * w, c * 5.0 * MM];
                    if p[2].abs() < 1e-6 || (p[2] + 4.0 * MM).abs() < 1e-6 || (p[0] - slab).abs() < 1e-6 || d.near(p) || ds.iter().any(|d| d.near(p)) { continue; }
                    let mut want = inp(p); for d in ds { if d.s(p) < 0.0 { want = d.add } } if inb(p) { want = i == 1 } asked += 1;
                    match point_in_body(&b, Point3::new(p[0], p[1], p[2])) { Ok(Inclusion::Inside) => if !want { wrong += 1 }, Ok(Inclusion::Outside) => if want { wrong += 1 }, _ => {} } }
                out += &format!(" a{i}:ok:{:016x}{}", hash(&b), if bad > 0 || wrong > 0 { format!(":BAD[check {bad} wrong {wrong}/{asked} {ds:?} then {d:?} slab {slab}]") } else { String::new() });
            }
        }
    }
    let o = Point3::new(0.0, 0.0, 0.0);
    let mut es: Vec<_> = cur.edges().filter(|&e| { let e = cur.edge(e).unwrap(); [e.start, e.end].iter().any(|&v| cur.vertex(v).unwrap().point.distance(o) < 3.0 * MM) }).map(|e| cur.edge(e).unwrap().name).collect();
    for i in 0..es.len() { let j = i + n(es.len() - i); es.swap(i, j); }
    for (i, e) in es.iter().take(4).enumerate() {
        let kind = if i % 2 == 0 { BlendKind::Fillet { radius: 0.1 * MM } } else { BlendKind::Chamfer(ryukei::blend::Chamfer::Equal { distance: 0.1 * MM }) };
        match std::panic::catch_unwind(|| blend(OpKey(950), cur, &[EdgeBlend { edge: *e, kind }])) {
            Err(_) => out += &format!(" b{i}:PANIC"),
            Ok(Err(x)) => { let t = format!("{x:?}"); out += &format!(" b{i}:no:{}", t.split(|c: char| c == '{').next().unwrap().trim().replace(' ', "")); }
            Ok(Ok((b, _))) => { let bad = check(&b).len() + check_intersections(&b).len(); out += &format!(" b{i}:ok:{:016x}{}", hash(&b), if bad > 0 { format!(":BAD[check {bad} edge {e:?} {ds:?}]") } else { String::new() }); }
        }
    }
    out
}

type G = (bool, Vec<D>);
fn replay(gs: &[G]) -> Result<Body, String> {
    let side = 24.0 * MM;
    let mut cur = primitive::block(OpKey(1), side, side, 4.0 * MM, &Rigid::translation(Vector3::new(-side / 2.0, -side / 2.0, -4.0 * MM))).unwrap().0;
    for (step, (add, g)) in gs.iter().enumerate() {
        let b: Vec<Body> = g.iter().enumerate().map(|(i, d)| d.body((10 * (step + 1) + i) as u128)).collect();
        let t: Vec<Tool> = b.iter().enumerate().map(|(i, body)| Tool { key: ToolKey(i as u128 + 1), body, place: Rigid::IDENTITY }).collect();
        cur = boolean(OpKey(100 + step as u128), if *add { BooleanOp::Unite } else { BooleanOp::Subtract }, &cur, &t).map_err(|e| format!("{e:?}"))?.0;
    }
    Ok(cur)
}
fn panics(gs: &[G]) -> bool { std::panic::catch_unwind(|| replay(gs).is_ok()).is_err() }
#[test]
fn rv_shrink() {
    let Ok(f) = std::env::var("RV_F") else { return };
    for l in std::fs::read_to_string(f).unwrap().lines() {
        let (id, rest) = l.split_once('|').unwrap();
        let mut gs: Vec<G> = rest.split('/').map(|g| { let v: Vec<D> = g.split(';').map(|d| { let n: Vec<f64> = d.split(',').map(|x| x.parse().unwrap()).collect(); D { x: n[0], y: n[1], r: n[2], k: 0.0, z0: n[3], z1: n[4], add: n[5] > 0.5, spin: n[6] } }).collect(); (v[0].add, v) }).collect();
        if !panics(&gs) { println!("S {id} no panic here {:?}", replay(&gs).map(|b| check(&b).len()).map_err(|e| e.split('{').next().unwrap().to_owned())); continue; }
        loop {
            let mut better = None;
            for i in 0..gs.len() { for j in 0..gs[i].1.len() {
                let mut h = gs.clone(); h[i].1.remove(j); if h[i].1.is_empty() { h.remove(i); }
                if !h.is_empty() && panics(&h) { better = Some(h); }
                let mut h = gs.clone(); if h[i].1[j].spin != 0.0 { h[i].1[j].spin = 0.0; if better.is_none() && panics(&h) { better = Some(h); } }
            } }
            match better { Some(h) => gs = h, None => break }
        }
        println!("S {id} {gs:?}");
    }
}
#[test]
fn rv_loops() {
    std::panic::set_hook(Box::new(|_| {}));
    let v = |k: &str, d: u64| std::env::var(k).map_or(d, |v| v.parse().unwrap());
    let (from, secs, t0) = (v("RV_FROM", 1), v("RV_SECS", 600), std::time::Instant::now());
    for c in 0..10_000u64 {
        let r: Vec<String> = (0..200).into_par_iter().map(|i| { let s = from + c * 200 + i; std::panic::catch_unwind(|| many(s)).unwrap_or(format!("{s} PANIC")) }).collect();
        for l in r { println!("R {l}"); } if t0.elapsed().as_secs() > secs { break; }
    }
}
