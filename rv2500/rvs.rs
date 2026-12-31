use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Vector3};
use ryukei::measure::{Entity, Properties, properties};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{check, primitive};
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } match properties(b, Entity::Body) { Ok(Properties::Body { volume, .. }) => volume.value(), _ => f64::NAN } }
fn op(o: BooleanOp, a: &Body, b: &Body) -> Result<Body, String> { boolean(OpKey(9), o, a, &[Tool { key: ToolKey(1), body: b, place: Rigid::IDENTITY }]).map(|x| x.0).map_err(|e| format!("{e:?}").chars().take(28).collect()) }
struct R(u64);
impl R { fn n(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }
  fn l(&mut self, a: f64, b: f64) -> f64 { (a.ln() + (b.ln() - a.ln()) * self.n()).exp() } }
fn both(r: f64, o: [f64; 3], s: [f64; 3]) -> f64 { let n = 400; let mut v = 0.0; for i in 0..n { for j in 0..n { let (x, y) = (o[0] + s[0] * (i as f64 + 0.5) / n as f64, o[1] + s[1] * (j as f64 + 0.5) / n as f64); let q = r * r - x * x - y * y; if q > 0.0 { let h = q.sqrt(); v += (h.min(o[2] + s[2]) - (-h).max(o[2])).max(0.0); } } } v * s[0] * s[1] / (n * n) as f64 }
fn one(name: &str, r: f64, o: [f64; 3], s: [f64; 3]) -> bool {
    let a = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0; let b = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::translation(Vector3::new(o[0], o[1], o[2]))).unwrap().0;
    let w = both(r, o, s); let (va, vb) = (4.0 / 3.0 * std::f64::consts::PI * r * r * r, s[0] * s[1] * s[2]); let mut bad = false; let mut out = String::new();
    for (n, k, want) in [("int", BooleanOp::Intersect, w), ("sub", BooleanOp::Subtract, va - w), ("uni", BooleanOp::Unite, va + vb - w)] { match op(k, &a, &b) { Err(e) => out += &format!(" {n}:{e}"), Ok(c) => { let d = vol(&c) - want; let wrong = d.abs() > 2e-3 * vb; bad |= wrong; out += &format!(" {n}:{}{}", if wrong { "WRONG" } else { "ok" }, if wrong { format!("({:+.1}% of the box, {} faces, check {})", 100.0 * d / vb, c.faces().count(), check::check(&c).len()) } else { String::new() }); } } }
    if bad || !name.is_empty() { println!("RVS {name} r{r:?} at {o:?} size {s:?}{out}"); } bad }
#[test]
fn rvs() {
    let (r, x0, w, d, l) = (0.05f64, 0.0125, 0.0008828718524182529, 0.011058141616068901, 0.006331813019263405); let top = 0.04841229182759271;
    one("exact", r, [x0 - w, -0.0, -top - 8e-9], [w, d, l]); one("plain zero", r, [x0 - w, 0.0, -top - 8e-9], [w, d, l]);
    for e in [0.0, 1e-9, 5e-9, 1e-8, 1.1e-8, 1.5e-8, 2e-8, 1e-7, 1e-6, -1e-9, -8e-9, -1e-7] { one(&format!("low by {e:e}"), r, [x0 - w, 0.0, -top - e], [w, d, l]); }
    one("round", r, [0.0115, 0.0, -0.0484123], [0.001, 0.011, 0.006]); one("outer side", r, [x0, 0.0, -top - 8e-9], [w, d, l]); one("other side", r, [x0 - w, -d, -top - 8e-9], [w, d, l]); one("wider", r, [x0 - 0.01, 0.0, -top - 8e-9], [0.01, d, l]); one("shorter", r, [x0 - w, 0.0, -top - 8e-9], [w, d, 0.002]);
    for y in [1e-9, 1e-8, 1e-7, 1e-6, -1e-8, -1e-6] { one(&format!("edge {y:e} aside"), r, [x0 - w, y, -top - 8e-9], [w, d, l]); }
    // how common: random boxes whose low corner's edge is just off the sphere
    let t0 = std::time::Instant::now(); let (mut n, mut bad) = (0, 0); let mut q = R(5);
    while t0.elapsed().as_secs() < 45 { let r = 0.05f64; let x0 = r * [0.25, 0.5, 0.6, 0.3][(q.n() * 4.0) as usize]; let top = (r * r - x0 * x0).sqrt(); let (w, d, l) = (r * q.l(1e-2, 0.9), r * q.l(1e-2, 1.0), top * q.l(0.05, 1.5)); let e = 1.2e-8 * q.n();
        n += 1; if one("", r, [x0 - w, 0.0, -top - e], [w, d, l]) { bad += 1; } }
    println!("RVS {bad} wrong of {n}");
}
#[test]
fn rvi() {
    // a cylinder standing on, in or through a plate with one hole, on the hole's axis or touching its wall inside
    let th = 0.004; let p = primitive::block(OpKey(1), 0.02, 0.02, th, &Rigid::translation(Vector3::new(-0.01, -0.01, 0.0))).unwrap().0;
    let rod = primitive::cylinder(OpKey(2), 0.003, 3.0 * th, &Rigid::translation(Vector3::new(0.0, 0.0, -th))).unwrap().0; let plate = op(BooleanOp::Subtract, &p, &rod).unwrap();
    for r2 in [0.001, 0.003, 0.002] { for (how, x) in [("beside", 0.003 + r2), ("inside", 0.003 - r2), ("centre", 0.0)] { for (z, h) in [(0.0, th), (0.0, 0.5 * th), (0.5 * th, th), (-0.5 * th, 2.0 * th), (-0.5 * th, th), (0.5 * th, 0.5 * th)] { for e in [0.0, 1e-9, -1e-8, 2e-8] {
        let c = primitive::cylinder(OpKey(3), r2, h, &Rigid::translation(Vector3::new(x + e, 0.0, z))).unwrap().0;
        for (n, k) in [("sub", BooleanOp::Subtract), ("uni", BooleanOp::Unite)] { if let Err(m) = op(k, &plate, &c) { println!("RVI r2 {r2} {how} z{z} h{h} e{e:e} {n} {m}"); } } } } } }
}
