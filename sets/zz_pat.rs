#![allow(warnings)]
use ryukei::boolean::{BooleanOp, Tool, ToolKey};
#[path = "turns/mod.rs"] mod turns; use turns::boolean; use ryukei::geom::{Rigid, Vector3}; use ryukei::{name::OpKey, primitive};
// CASE holes|sinks|pockets, N, REPS, THREADS (0: as rayon has it)
#[test] fn pat() { let g = |k: &str, d: usize| std::env::var(k).map_or(d, |x| x.parse().unwrap()); let case = std::env::var("CASE").unwrap_or("holes".into()); let (n, reps, th) = (g("N", 1000), g("REPS", 5), g("THREADS", 1));
 let id = Rigid::IDENTITY; let plate = primitive::block(OpKey(1), 0.41, 0.26, 0.01, &id).unwrap().0;
 let tool = match case.as_str() { "holes" => primitive::cylinder(OpKey(2), 0.0025, 0.03, &id), "sinks" => primitive::frustum(OpKey(2), 0.001, 0.004, 0.02, &id), _ => primitive::block(OpKey(2), 0.005, 0.005, 0.03, &id) }.unwrap().0;
 let ts: Vec<Tool> = (0..n).map(|i| Tool { key: ToolKey(i as u128 + 1), body: &tool, place: Rigid::translation(Vector3::new(0.01 + 0.01 * (i % 40) as f64, 0.01 + 0.01 * (i / 40) as f64, -0.008)) }).collect();
 let run = || { let mut v: Vec<f64> = (0..reps).map(|_| { let s = std::time::Instant::now(); std::hint::black_box(boolean(OpKey(3), BooleanOp::Subtract, &plate, &ts).unwrap()); s.elapsed().as_secs_f64() * 1e3 }).collect(); v.sort_by(f64::total_cmp); println!("PAT {case} {n} t{th} min {:.2} median {:.2}", v[0], v[v.len() / 2]); };
 if th == 0 { run() } else { rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap().install(run) } }
