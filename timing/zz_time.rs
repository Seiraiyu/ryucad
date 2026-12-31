//! Hole patterns and slanted holes, timed on one thread: least of REPS each.
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3}; use ryukei::name::OpKey; use ryukei::primitive; use ryukei::topo::Body;
use std::hash::{DefaultHasher, Hash, Hasher};
fn at(x: f64, y: f64, z: f64, lean: f64) -> Rigid { let (s, c) = lean.to_radians().sin_cos(); Rigid::from_frame(&Frame::new(Point3::new(x, y, z), Vector3::new(0.0, s, c), Vector3::new(1.0, 0.0, 0.0)).unwrap()) }
fn run(name: &str, base: &Body, rod: &Body, places: &[Rigid]) {
    let reps = std::env::var("REPS").map_or(5, |s| s.parse().unwrap());
    let tools: Vec<Tool> = places.iter().enumerate().map(|(i, p)| Tool { body: rod, place: *p, key: ToolKey(i as u128 + 1) }).collect();
    let (mut best, mut h) = (f64::INFINITY, 0);
    for _ in 0..reps { let t = std::time::Instant::now(); let r = boolean(OpKey(9), BooleanOp::Subtract, base, &tools); best = best.min(t.elapsed().as_secs_f64());
        let mut d = DefaultHasher::new(); match r { Ok(b) => { ryukei::codec::encode_body(&b.0).hash(&mut d); h = d.finish() } Err(e) => { println!("{name} {e:?}"); return } } }
    println!("{name} {:.3} ms {h:016x}", best * 1e3);
}
#[test]
fn time() {
    let id = Rigid::IDENTITY;
    let plate = primitive::block(OpKey(1), 0.5, 0.32, 0.01, &id).unwrap().0;
    let rod = primitive::cylinder(OpKey(5), 0.0025, 0.06, &Rigid::translation(Vector3::new(0.0, 0.0, -0.03))).unwrap().0;
    let grid = |nx: usize, ny: usize, lean: f64| -> Vec<Rigid> { (0..nx * ny).map(|i| at(0.018 + 0.012 * (i % nx) as f64, 0.016 + 0.012 * (i / nx) as f64, 0.005, lean)).collect() };
    run("plate_1000_upright", &plate, &rod, &grid(40, 25, 0.0));
    run("plate_200_leaning_30", &plate, &rod, &grid(20, 10, 30.0));
    let side = |k: usize, r: f64, lean: f64| -> Rigid { let a = k as f64 * 0.7; let (s, c) = a.sin_cos(); let (sl, cl) = f64::to_radians(lean).sin_cos(); Rigid::from_frame(&Frame::new(Point3::new(r * c, r * s, 0.0), Vector3::new(cl * c, cl * s, sl), Vector3::new(-s, c, 0.0)).unwrap()) };
    let pipe = primitive::cylinder(OpKey(1), 0.05, 0.4, &Rigid::translation(Vector3::new(0.0, 0.0, -0.2))).unwrap().0;
    let cone = primitive::cone(OpKey(1), 0.15, 0.1125, &Rigid::translation(Vector3::new(0.0, 0.0, -0.075))).unwrap().0;
    let ball = primitive::sphere(OpKey(1), 0.05, &id).unwrap().0;
    let ring = primitive::torus(OpKey(1), 0.05, 0.015, &id).unwrap().0;
    for (n, b, r) in [("cylinder", &pipe, 0.05), ("cone", &cone, 0.05), ("sphere", &ball, 0.05), ("ring", &ring, 0.065)] { for lean in [10.0, 30.0, 60.0] { run(&format!("{n}_leaning_{lean}"), b, &rod, &[side(1, r, lean)]); } }
    let many: Vec<Rigid> = (0..60).map(|i| { let a = (i % 12) as f64 * std::f64::consts::TAU / 12.0; let (s, c) = a.sin_cos(); Rigid::from_frame(&Frame::new(Point3::new(0.05 * c, 0.05 * s, -0.08 + 0.04 * (i / 12) as f64), Vector3::new(c, s, 0.5).normalize().unwrap().get(), Vector3::new(-s, c, 0.0)).unwrap()) }).collect();
    let short = primitive::cylinder(OpKey(5), 0.0025, 0.03, &Rigid::translation(Vector3::new(0.0, 0.0, -0.015))).unwrap().0;
    run("cylinder_60_leaning", &pipe, &short, &many);
}
