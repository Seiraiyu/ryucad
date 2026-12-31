use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean}; use ryukei::geom::{Rigid, Vector3}; use ryukei::{name::OpKey, primitive};
fn cpu() -> f64 { let s = std::fs::read_to_string("/proc/self/schedstat").unwrap(); s.split(' ').next().unwrap().parse::<f64>().unwrap() * 1e-6 }
#[test] fn holes() { let id = Rigid::IDENTITY; let plate = primitive::block(OpKey(1), 0.41, 0.26, 0.01, &id).unwrap().0; let rod = primitive::cylinder(OpKey(2), 0.0025, 0.03, &id).unwrap().0;
 let ts: Vec<Tool> = (0..1000).map(|i| Tool { key: ToolKey(i as u128 + 1), body: &rod, place: Rigid::translation(Vector3::new(0.01 + 0.01 * (i % 40) as f64, 0.01 + 0.01 * (i / 40) as f64, -0.01)) }).collect();
 let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
 let mut v: Vec<f64> = (0..7).map(|_| pool.install(|| { let t = || std::fs::read_to_string("/proc/thread-self/schedstat").unwrap().split(' ').next().unwrap().parse::<f64>().unwrap() * 1e-6; let a = t(); std::hint::black_box(boolean(OpKey(3), BooleanOp::Subtract, &plate, &ts).unwrap()); t() - a })).collect(); v.sort_by(f64::total_cmp); println!("HOLES cpu ms min {:.1} median {:.1}", v[0], v[3]); let _ = cpu; }
