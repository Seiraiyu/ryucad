//! Review probe.
mod common;
use common::*;
use ryukei_testkit::Lcg;
use ryumate::*;
use std::time::Instant;

/// Whether every mate of `asm` holds at `p`, reckoned here by hand:
/// origins, axes, driven values, within twice a tolerance, and stops.
fn holds(asm: &Assembly, p: &Solved) -> Result<(), String> {
    let at = p.assembly(asm);
    for (id, b) in &asm.bodies {
        if b.fixed && at.bodies[id].pose != b.pose { return Err(format!("fixed {id} moved")); }
    }
    for (id, m) in &at.mates {
        let (a, b) = (world(&at, &m.a), world(&at, &m.b));
        let d = sub(b.origin, a.origin);
        let col = |p: &Pose, k: usize| [p.rotation[0][k], p.rotation[1][k], p.rotation[2][k]];
        let (z, x, y) = (col(&a, 2), col(&a, 0), col(&a, 1));
        let along = dot(d, z);
        let side = (dot(d, x).powi(2) + dot(d, y).powi(2)).sqrt();
        let len = dot(d, d).sqrt();
        let (lin, ang) = (2e-8 * 3.0, 1e-6);
        let par = same(z, col(&b, 2), ang);
        let ok = match m.kind {
            Kind::Ball => len < lin,
            Kind::Fastened => len < lin && par && same(x, col(&b, 0), ang),
            Kind::Revolute { .. } => len < lin && par,
            Kind::Slider { distance } => side < lin && par && same(x, col(&b, 0), ang) && distance.is_none_or(|s| (along - s).abs() < lin),
            Kind::Cylindrical { distance, .. } => side < lin && par && distance.is_none_or(|s| (along - s).abs() < lin),
            Kind::Planar { distance, .. } => par && (along - distance).abs() < lin,
        };
        if !ok { return Err(format!("mate {id} {:?} off: len {len:e} side {side:e} along {along:e} par {par}", m.kind)); }
    }
    Ok(())
}

#[test]
fn rv_random() {
    let (mut solved, mut newly, mut refused, mut bad) = (0, 0, 0, 0);
    let (mut t0, mut t1, mut worst) = (0.0, 0.0, 0.0f64);
    for seed in 9_000_000..9_040_000u64 {
        let mut asm = troubled(seed);
        // A third get a second jostle right round; a third, mates a hair apart.
        if seed % 3 == 1 { let mut g = Lcg::new(seed ^ 77); jostle(&mut asm, &mut g, 3.14, 0.0); }
        if seed % 3 == 2 {
            let mut g = Lcg::new(seed ^ 99);
            for m in asm.mates.values_mut() { m.b.frame.origin[0] += g.next_f64(-2.0e-8, 2.0e-8); }
        }
        let t = Instant::now(); let plain = solve(&asm).unwrap(); let a = t.elapsed().as_secs_f64();
        let t = Instant::now(); let s = solve_starting_anew(&asm).unwrap(); let b = t.elapsed().as_secs_f64();
        if plain.report.converged {
            solved += 1;
            if s != plain || s.anew { bad += 1; println!("RV BAD {seed}: solves today and differs"); }
        } else {
            t0 += a; t1 += b; worst = worst.max(b / a);
            if s.report.converged {
                newly += 1;
                if !s.anew { bad += 1; println!("RV BAD {seed}: newly solved, not said"); }
                if let Err(e) = holds(&asm, &s) { bad += 1; println!("RV BAD {seed}: {e}"); }
                let again = solve(&s.assembly(&asm)).unwrap();
                if !again.report.converged || again.report.iterations != 0 { bad += 1; println!("RV BAD {seed}: not at rest {} {}", again.report.converged, again.report.iterations); }
            } else {
                refused += 1;
                let limits = asm.mates.values().any(|m| !m.limits.is_none());
                if s.report.conflicting != plain.report.conflicting || (limits && s != plain) {
                    bad += 1; println!("RV BAD {seed}: refused otherwise, anew {}: {:?} {:?}", s.anew, plain.report.conflicting, s.report.conflicting);
                }
            }
        }
    }
    println!("RV random: {solved} solve today, {newly} newly, {refused} refused, {bad} bad; failing ones took {:.2} times as long, at worst {worst:.1}", t1 / t0);
}

/// Solves that fail at the size of the strict limits.
#[test]
fn rv_big_failures() {
    for (name, n, loops) in [("star of 1000 on one free plate", 1000u32, false), ("chain of 200 whose ends can't meet", 200, true), ("chain of 60", 60, true)] {
        let mut asm = Assembly::default();
        asm.bodies.insert(0, fixed(Pose::IDENTITY));
        for k in 1..=n {
            let (parent, step) = if loops { (k - 1, 0.02) } else { (0, 0.02 * f64::from(k)) };
            let place = asm.bodies[&parent].pose.then_after(&moved([step, 0.0, 0.0]));
            asm.bodies.insert(k, free(place));
            asm.mates.insert(k, Mate { kind: Kind::Revolute { angle: None }, a: on(parent, moved([step, 0.0, 0.0])), b: on(k, Pose::IDENTITY), limits: Limits::NONE });
        }
        // One that can't hold: past the chain's reach, or a pin's second mate.
        let far = 0.02 * f64::from(n) + if loops { 0.05 } else { 0.01 };
        asm.mates.insert(100_000, Mate { kind: Kind::Ball, a: on(0, moved([far, 0.0, 0.0])), b: on(n, Pose::IDENTITY), limits: Limits::NONE });
        let best = |f: &dyn Fn() -> Solved| { let mut t = f64::INFINITY; let mut s = None; for _ in 0..3 { let u = Instant::now(); s = Some(f()); t = t.min(u.elapsed().as_secs_f64()); } (t * 1e3, s.unwrap()) };
        let (a, p) = best(&|| solve(&asm).unwrap());
        let (b, s) = best(&|| solve_starting_anew(&asm).unwrap());
        println!("RV big {name}: holds {} {}; main {a:.1} ms, now {b:.1} ms, {:.1} times; same {}", p.report.converged, s.report.converged, b / a, p == s);
    }
}
