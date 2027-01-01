//! Scratch: review probe.
mod common;
use common::*;
use ryukei_testkit::Lcg;
use ryumate::{Assembly, Kind, Limits, Mate, Pose, solve_hubs_past};
use std::sync::Mutex;

fn ten(e: f64) -> f64 { 10f64.powi(e.round() as i32) }

fn build(g: &mut Lcg) -> (Assembly, String) {
    let hubs = 1 + (g.next_u64() % 3) as u32;
    let stacks = if std::env::var("BIG").is_ok() { 75 + (g.next_u64() % 25) as u32 } else { 17 + (g.next_u64() % 12) as u32 };
    let size = ten(g.next_f64(-3.0, 2.0));
    let spread = g.next_f64(0.0, 5.0); // how much smaller some parts are
    let mut asm = Assembly::default();
    let mut m = 1000;
    let p1 = pose(g, size);
    if g.next_u64() % 4 == 0 { asm.bodies.insert(1, fixed(p1)); } else { asm.bodies.insert(1, free(p1)); }
    let mut join = |asm: &mut Assembly, g: &mut Lcg, a: u32, b: u32, near: f64, tiny: f64| {
        let (k, motion) = if g.next_u64() % 3 == 0 { (Kind::Fastened, Pose::IDENTITY) } else { kind(g, tiny) };
        let (fa, fb) = (pose(g, near), pose(g, tiny));
        let at = asm.bodies[&a].pose.then_after(&fa).then_after(&motion).then_after(&fb.inverse());
        asm.bodies.insert(b, free(at));
        asm.mates.insert(m, Mate { kind: k, a: on(a, fa), b: on(b, fb), limits: Limits::NONE });
        m += 1;
    };
    for h in 2..=hubs { join(&mut asm, g, h - 1, h, size, size); }
    let mut id = 100;
    for s in 0..stacks {
        let mut o = 1 + s % hubs;
        for k in 0..1 + g.next_u64() % 4 {
            let tiny = size * ten(-g.next_f64(0.0, spread));
            join(&mut asm, g, o, id, if k == 0 { size } else { tiny }, tiny);
            o = id; id += 1;
        }
    }
    let ids: Vec<u32> = asm.mates.keys().copied().collect();
    let mut what = String::new();
    // Up to three faults: loops closed exactly or a little off, repeats, near repeats.
    for f in 0..g.next_u64() % 4 {
        let pick = ids[(g.next_u64() % ids.len() as u64) as usize];
        let mut again = asm.mates[&pick];
        let by = ten(-g.next_f64(3.0, 14.0));
        match g.next_u64() % 6 {
            0 => { what += "twice "; }
            1 => { again.a.frame = nudged(g, &again.a.frame, by, by * size); what += &format!("near {by:e} "); }
            2 => { again.kind = Kind::Ball; what += "ball "; }
            3 => { again.a.frame.origin[0] += size * 0.1; what += "against "; }
            _ => {
                let b: Vec<u32> = asm.bodies.keys().copied().filter(|b| *b >= 100).collect();
                let (a, c) = (b[(g.next_u64() % b.len() as u64) as usize], b[(g.next_u64() % b.len() as u64) as usize]);
                if a == c { continue; }
                let near = pose(g, size * by);
                let fr = asm.bodies[&a].pose.inverse().then_after(&asm.bodies[&c].pose).then_after(&near);
                let (k, _) = kind(g, size);
                again = Mate { kind: if g.next_u64() % 2 == 0 { Kind::Ball } else { k }, a: on(a, fr), b: on(c, near), limits: Limits::NONE };
                what += "loop ";
            }
        }
        asm.mates.insert(5000 + f as u32, again);
    }
    if g.next_u64() % 3 == 0 { jostle(&mut asm, g, 0.02, size * 0.005); what += "jostled "; }
    (asm, format!("size {size:e} spread {spread:.1} hubs {hubs} stacks {stacks} {what}"))
}

#[test]
fn rev() {
    let get = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (lo, n) = (get("LO", 0), get("N", 600));
    let next = std::sync::atomic::AtomicU64::new(lo);
    let t = Mutex::new((0usize, 0usize, 0f64, 0usize, 0usize));
    std::thread::scope(|s| for _ in 0..6 { s.spawn(|| loop {
        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if seed >= lo + n { return; }
        let mut g = Lcg::new(seed ^ 0x5eed_0000);
        let (asm, what) = build(&mut g);
        let Ok((d, _)) = solve_hubs_past(&asm, usize::MAX) else { t.lock().unwrap().4 += 1; continue };
        let (h, by) = solve_hubs_past(&asm, if std::env::var("BIG").is_ok() { 1000 } else { 0 }).unwrap();
        let (a, b) = (&d.report, &h.report);
        let mut bad = Vec::new();
        if d.poses != h.poses { bad.push("poses".to_string()); }
        if a.mates != b.mates { bad.push("mates".into()); }
        if (a.converged, a.iterations, a.changed, a.state, a.dof) != (b.converged, b.iterations, b.changed, b.state, b.dof) { bad.push(format!("report {:?} {:?}", (a.state, a.dof), (b.state, b.dof))); }
        if a.redundant != b.redundant || a.conflicting != b.conflicting { bad.push("sets".into()); }
        if a.values != b.values { bad.push("values".into()); }
        let mut far = 0f64; let mut flips = 0;
        for (id, p) in &a.bodies {
            let q = &b.bodies[id]; let (f, k) = (&p.freedom, &q.freedom);
            let c = |f: &ryumate::Freedom| (f.dof, f.translations.len(), f.rotations.len());
            if p.state != q.state || c(f) != c(k) { bad.push(format!("body {id}: {:?} {:?} / {:?} {:?}", p.state, c(f), q.state, c(k))); continue; }
            let mut dirs: Vec<([f64; 3], [f64; 3], f64)> = f.translations.iter().zip(&k.translations).map(|(x, y)| (*x, *y, 1.0)).collect();
            let sz = 1f64.max(asm.bodies.values().flat_map(|b| b.pose.origin).fold(0.0, |m, x| m.max(x.abs())));
            for (x, y) in f.rotations.iter().zip(&k.rotations) { dirs.push((x.direction, y.direction, 1.0)); dirs.push((x.through, y.through, sz)); }
            for (x, y, s) in dirs {
                let e = |g: f64| (0..3).map(|i| (x[i] - g * y[i]).abs()).fold(0.0, f64::max) / s;
                if e(-1.0) < 1e-6 && e(1.0) > 1e-3 { flips += 1; } else { far = far.max(e(1.0)); }
            }
        }
        if far > 1e-7 { bad.push(format!("far {far:e}")); }
        let mut t = t.lock().unwrap();
        t.0 += 1; t.1 += by; t.2 = t.2.max(far); t.3 += flips;
        if !bad.is_empty() { println!("SEED {seed} by {by} {what}: {}", bad.join("; ").chars().take(400).collect::<String>()); }
    }); });
    println!("TOTAL (cases, read by hubs, furthest, flips, refused) {:?}", t.lock().unwrap());
}
