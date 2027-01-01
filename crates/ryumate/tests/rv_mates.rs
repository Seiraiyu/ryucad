//! Scratch: review probe, not for merging. Random assemblies solved; every
//! bit of every pose and report, to compare two builds.
#[allow(unused)]
mod common;
use common::*;
use ryukei_testkit::Lcg;
use ryumate::{Assembly, Kind, Limits, Mate, Pose, solve, solve_starting_anew};
fn h(s: &str) -> u64 { s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)) }
#[test]
fn rv_mates() {
    let n: u64 = std::env::var("RV_N").map_or(1500, |v| v.parse().unwrap());
    let next = std::sync::atomic::AtomicU64::new(0);
    let all = std::sync::Mutex::new(std::collections::BTreeMap::new());
    std::thread::scope(|s| for _ in 0..4 { s.spawn(|| loop {
        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if i >= n { break; }
        let mut g = Lcg::new(i * 7919 + 5); g.next_u64();
        let bodies = match i % 50 { 49 => 105 + i as u32 % 90, k if k > 40 => 20 + i as u32 % 40, _ => 2 + i as u32 % 14 };
        let mut asm = Assembly::default();
        asm.bodies.insert(0, if i % 3 == 0 { fixed(pose(&mut g, 0.1)) } else { free(pose(&mut g, 0.1)) });
        for b in 1..bodies {
            let a = if g.next_u64() >> 62 == 0 && b > 1 { (g.next_u64() >> 20) as u32 % b } else { 0 };
            let (fa, fb) = (pose(&mut g, 0.1), pose(&mut g, 0.05));
            let at = asm.bodies[&a].pose.then_after(&fa).then_after(&fb.inverse());
            asm.bodies.insert(b, free(at));
            let kind = match g.next_u64() >> 61 { 0 => Kind::Revolute { angle: None }, 1 => Kind::Ball, 2 => Kind::Slider { distance: None }, _ => Kind::Fastened };
            asm.mates.insert(1000 + b, Mate { kind, a: on(a, fa), b: on(b, fb), limits: Limits::NONE });
        }
        let by = [1e-3, 1e-4, 1e-2, 0.05][(i / 7) as usize % 4];
        if i % 2 == 0 { jostle(&mut asm, &mut g, by * 10., by); } else { asm.mates.get_mut(&1001).unwrap().a.frame.origin[2] += by; }
        let r = if i % 5 == 0 { solve_starting_anew(&asm) } else { solve(&asm) };
        let text = format!("{r:?}");
        let line = match &r { Ok(s) => format!("{i} {bodies} bodies, {} steps, {} {:016x}", s.report.iterations, s.report.converged, h(&text)), Err(e) => format!("{i} {e:?}") };
        let _: Pose = Pose::IDENTITY;
        all.lock().unwrap().insert(i, line);
    }); });
    for l in all.into_inner().unwrap().values() { println!("RVL {l}"); }
}
