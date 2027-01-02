use rayon::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, UnitVector3, Vector3};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
const MM: f64 = 1e-3; const H: f64 = 4.0 * MM;
fn at(x: f64, y: f64, z: f64) -> Rigid { Rigid::translation(Vector3::new(x, y, z)) }
fn join(k: u128, op: BooleanOp, a: &Body, b: &Body) -> Result<Body, String> { boolean(OpKey(k), op, a, &[Tool { key: ToolKey(1), body: b, place: Rigid::IDENTITY }]).map(|b| b.0).map_err(|e| format!("{e:?}").split(|c| c == '{' || c == '(').next().unwrap().into()) }
fn one(seed: u64) -> String {
    let mut x = seed.wrapping_mul(0x9e3779b97f4a7c15) | 1; let mut n = |m: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) % m };
    let block = primitive::block(OpKey(1), 24.0 * MM, 24.0 * MM, H, &at(-12.0 * MM, -12.0 * MM, 0.0)).unwrap().0;
    let near = n(2) == 0; let w = if near { 1 } else { n(5) }; let below = at(0.0, 0.0, -H);
    let (tool, rim, name) = match w { 0 => (primitive::cylinder(OpKey(2), 3.0 * MM, 3.0 * H, &below).unwrap().0, 3.0 * MM, "cyl"), 1 | 2 | 3 => (primitive::frustum(OpKey(2), 1.0 * MM, 4.0 * MM, 3.0 * H, &below).unwrap().0, 3.0 * MM, "cone"), _ => (primitive::torus(OpKey(2), 3.0 * MM, MM, &at(0.0, 0.0, H)).unwrap().0, 4.0 * MM, "ring") };
    let mut b = join(100, BooleanOp::Subtract, &block, &tool).unwrap(); let turn0 = n(3) as f64 * 1.1; let mut out = format!("{seed} {name} t{turn0}");
    for k in 0..(2 + n(2)) {
        let r = [0.25, 0.5, 1.0, 1.0, 1.5][n(5) as usize] * MM; let over = if near { 12.0 + n(500) as f64 / 10.0 } else { n(700) as f64 / 10.0 - 10.0 } * 1e-9; let add = near || n(4) != 0;
        let spin = [0.0, 1.0, std::f64::consts::PI, 2.0][n(4) as usize]; let turn = turn0 + if near { 0.0 } else { 1.0 } * [0.0, 0.0, 1e-7, 1e-6, 1e-5][n(5) as usize] * (n(200) as f64 / 100.0 - 1.0);
        let d = rim + r - over; let place = at(d * turn.cos(), d * turn.sin(), if add { H } else { H - MM }).then_after(&Rigid::rotation(UnitVector3::Z, spin));
        let pin = primitive::cylinder(OpKey(3 + k as u128), r, 2.0 * MM, &place).unwrap().0;
        out += &format!(" | {}{:.2} over {:.1} spin {spin:.1} dt {:.1e}", if add { '+' } else { '-' }, r / MM, over * 1e9, turn - turn0);
        match join(101 + k as u128, if add { BooleanOp::Unite } else { BooleanOp::Subtract }, &b, &pin) {
            Err(e) => out += &format!(" no:{e}"),
            Ok(c) => { let f = check(&c); let g = check_intersections(&c).len(); let h = format!("{c:?}").bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3)); out += &format!(" ok:{h:016x}"); if !f.is_empty() || g > 0 { return out + &format!(" BAD {g} {f:?}"); } b = c; }
        }
    }
    out
}
#[test]
fn rv_over() {
    std::panic::set_hook(Box::new(|_| {})); let v = |k: &str, d: u64| std::env::var(k).map_or(d, |v| v.parse().unwrap()); let t0 = std::time::Instant::now();
    (0..4u64).into_par_iter().for_each(|w| { let mut s = v("RV_FROM", 1) + w; while t0.elapsed().as_secs() < v("RV_SECS", 20) { let l = std::panic::catch_unwind(|| one(s)).unwrap_or(format!("{s} PANIC")); println!("\nR {l}"); s += 4; } });
}
