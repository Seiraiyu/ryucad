use ryukei::boolean::{BooleanOp, Tool, ToolKey};
#[path = "turns/mod.rs"] mod turns; use turns::boolean;
use ryukei::geom::{Rigid, Vector3};
use ryukei::topo::Body;
use ryukei::{name::OpKey, primitive};
use std::time::Instant;
fn t(x: f64, y: f64, z: f64) -> Rigid { Rigid::translation(Vector3::new(x, y, z)) }
fn time(what: &str, n: usize, a: &Body, tools: &[(Body, Rigid)]) {
    let ts: Vec<Tool> = tools.iter().enumerate().map(|(i, (b, p))| Tool { key: ToolKey(i as u128 + 1), body: b, place: *p }).collect();
    let mut all: Vec<f64> = (0..n).map(|_| { let s = Instant::now(); std::hint::black_box(boolean(OpKey(3), BooleanOp::Subtract, a, &ts).unwrap()); s.elapsed().as_secs_f64() * 1e3 }).collect();
    all.sort_by(f64::total_cmp);
    println!("TIME {what}: min {:.3} median {:.3} ms", all[0], all[n / 2]);
}
#[test]
fn cost() {
    let cone = primitive::cone(OpKey(1), 0.1, 0.1, &Rigid::IDENTITY).unwrap().0;
    let b = primitive::block(OpKey(2), 0.02, 0.02, 0.2, &Rigid::IDENTITY).unwrap().0;
    time("one box out of a cone", 200, &cone, &[(b, t(0.03, -0.007, 0.01))]);
    let p = primitive::block(OpKey(2), 0.004, 0.003, 0.2, &Rigid::IDENTITY).unwrap().0;
    let mut pockets = vec![];
    for i in 0..10 { for j in 0..10 { pockets.push((p.clone(), t(-0.0412 + 0.0087 * i as f64, -0.0405 + 0.0083 * j as f64, 0.01 + 0.0001 * (i + j) as f64))); } }
    time("100 pockets in a cone", 9, &cone, &pockets);
    let plate = primitive::block(OpKey(1), 0.41, 0.26, 0.01, &Rigid::IDENTITY).unwrap().0;
    let sink = primitive::cone(OpKey(2), 0.004, 0.02, &Rigid::IDENTITY).unwrap().0;
    let mut sinks = vec![];
    for i in 0..40 { for j in 0..25 { sinks.push((sink.clone(), t(0.01 + 0.01 * i as f64, 0.01 + 0.01 * j as f64, 0.005))); } }
    time("1,000 cone sinks in a plate", 9, &plate, &sinks);
}
