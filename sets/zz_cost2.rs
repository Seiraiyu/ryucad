use ryukei::boolean::{BooleanOp, Tool, ToolKey};
#[path = "turns/mod.rs"] mod turns; use turns::boolean;
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::topo::Body;
use ryukei::{name::OpKey, primitive};
use std::time::Instant;
fn t(x: f64, y: f64, z: f64) -> Rigid { Rigid::translation(Vector3::new(x, y, z)) }
fn time(what: &str, n: usize, op: BooleanOp, a: &Body, tools: &[(Body, Rigid)]) {
    let ts: Vec<Tool> = tools.iter().enumerate().map(|(i, (b, p))| Tool { key: ToolKey(i as u128 + 1), body: b, place: *p }).collect();
    let mut ok = true; let mut all: Vec<f64> = (0..n).map(|_| { let s = Instant::now(); ok &= std::hint::black_box(boolean(OpKey(3), op, a, &ts)).is_ok(); s.elapsed().as_secs_f64() * 1e3 }).collect();
    all.sort_by(f64::total_cmp);
    println!("TIME {what}{}: min {:.3} median {:.3} ms", if ok { "" } else { " REFUSED" }, all[0], all[n / 2]);
}
#[test]
fn cost2() {
    let id = Rigid::IDENTITY; let bl = |x: f64, y: f64, z: f64| primitive::block(OpKey(2), x, y, z, &id).unwrap().0;
    let plate = primitive::block(OpKey(1), 0.41, 0.26, 0.01, &id).unwrap().0; let rod = primitive::cylinder(OpKey(2), 0.0025, 0.03, &id).unwrap().0;
    let holes: Vec<_> = (0..1000).map(|i| (rod.clone(), t(0.01 + 0.01 * (i % 40) as f64, 0.01 + 0.01 * (i / 40) as f64, -0.01))).collect();
    time("1,000 holes in a plate", 9, BooleanOp::Subtract, &plate, &holes);
    let ball = primitive::sphere(OpKey(1), 0.05, &id).unwrap().0; let cyl = primitive::cylinder(OpKey(1), 0.05, 0.4, &id).unwrap().0; let ring = primitive::torus(OpKey(1), 0.05, 0.015, &id).unwrap().0;
    time("one box out of a sphere", 100, BooleanOp::Subtract, &ball, &[(bl(0.02, 0.01, 0.02), t(0.03, 0.0, 0.0))]);
    time("one box out of a torus", 60, BooleanOp::Subtract, &ring, &[(bl(0.02, 0.01, 0.02), t(0.05, 0.0, 0.0))]);
    let out = |n: Vector3, d: f64| Rigid::from_frame(&Frame::new(Point3::ORIGIN + n * d, n, n.cross(Vector3::new(0.36, -0.48, 0.8))).unwrap());
    let posts: Vec<_> = (0..60).map(|i| { let z = 1.0 - (2 * i + 1) as f64 / 60.0; let a = 2.399963 * i as f64; let q = (1.0 - z * z).sqrt(); (bl(0.004, 0.003, 0.01), out(Vector3::new(q * ryukei::math::cos(a), q * ryukei::math::sin(a), z), 0.045)) }).collect();
    time("60 posts on a sphere", 15, BooleanOp::Unite, &ball, &posts); time("60 pockets in a sphere", 15, BooleanOp::Subtract, &ball, &posts);
    let pk: Vec<_> = (0..100).map(|i| { let a = 0.6283185307 * (i % 10) as f64 + 0.1; let n = Vector3::new(ryukei::math::cos(a), ryukei::math::sin(a), 0.0); (bl(0.004, 0.003, 0.01), Rigid::translation(Vector3::new(0.0, 0.0, 0.03 + 0.035 * (i / 10) as f64)).then_after(&Rigid::from_frame(&Frame::new(Point3::ORIGIN + n * 0.045, n, Vector3::new(0.0, 0.0, 1.0)).unwrap()))) }).collect();
    time("100 pockets in a cylinder", 9, BooleanOp::Subtract, &cyl, &pk);
    // Every tool grazing: what the new questions cost where they are all asked.
    let pins: Vec<_> = (0..100).map(|i| (rod.clone(), Rigid::translation(Vector3::new(0.0, 0.0, 0.03 + 0.035 * (i / 10) as f64)).then_after(&{ let a = 0.6283185307 * (i % 10) as f64 + 0.1; let n = Vector3::new(ryukei::math::cos(a), ryukei::math::sin(a), 0.0); Rigid::from_frame(&Frame::new(Point3::ORIGIN + n * 0.04, n, Vector3::new(0.0, 0.0, 1.0)).unwrap()) }))).collect();
    time("100 round pins on a cylinder", 9, BooleanOp::Unite, &cyl, &pins);
}
