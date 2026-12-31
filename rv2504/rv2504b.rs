// boxes lined up with the seam and axes of a round solid, one to three at once, and turned solids as tools; outcomes only, with the volumes' balance when asked
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, UnitVector3, Vector3};
use ryukei::measure::{Entity, Properties, properties};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{check, primitive};
struct R(u64);
impl R { fn n(&mut self) -> f64 { self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15); let mut z = self.0; z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }
  fn k(&mut self, n: usize) -> usize { ((self.n() * n as f64) as usize).min(n - 1) } fn of(&mut self, a: &[f64]) -> f64 { a[self.k(a.len())] } }
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } match properties(b, Entity::Body) { Ok(Properties::Body { volume, .. }) => volume.value(), _ => f64::NAN } }
#[test]
fn rv2504b() {
    let env = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap()); let (n, secs, weigh) = (env("N", 100000), env("SECS", 55), env("VOL", 0) == 1); let fam = std::env::var("FAM").unwrap(); let kind = std::env::var("KIND").unwrap(); let t0 = std::time::Instant::now();
    let only: Option<Vec<u64>> = std::env::var("ONLY").ok().map(|f| std::fs::read_to_string(f).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect());
    for i in 0..n {
        if t0.elapsed().as_secs() >= secs { println!("CUT {i}"); break; } if only.as_ref().is_some_and(|o| !o.contains(&i)) { continue; }
        let mut q = R(i * 104729 + 7); let r = q.of(&[0.002, 0.005, 0.0125, 0.02, 0.05]); let h = r * q.of(&[1.0, 2.0, 3.0]); let id = Rigid::IDENTITY; let k = OpKey(1);
        let a = match kind.as_str() { "sphere" => primitive::sphere(k, r, &id), "cyl" => primitive::cylinder(k, r, h, &id), "cone" => primitive::cone(k, r, h, &id), "fru" => primitive::frustum(k, r, r * 0.5, h, &id), _ => primitive::torus(k, r, r * 0.25, &id) }.unwrap().0;
        let count = if fam == "one" { 1 } else { 2 + q.k(2) }; let f = [0.1, 0.2, 0.25, 0.3, 0.5, 0.6, 0.75, 0.8, 1.0, 1.25, 1.5, 2.0]; let mut tools = vec![]; let mut said = String::new();
        for t in 0..count {
            let turn = Rigid::rotation(UnitVector3::Z, q.of(&[0.0, 0.0, 0.0, 1.0, 2.0, 0.5]) * std::f64::consts::FRAC_PI_2);
            let b = if q.k(4) == 0 && fam != "one" { let (r2, h2) = (r * q.of(&f), r * q.of(&f)); let at = [r * q.of(&[0.0, 0.5, 1.0, -1.0, 0.75]), r * q.of(&[0.0, 0.0, 0.5]), r * q.of(&[0.0, -0.5, 0.5, 1.0])]; said += &format!(" cyl {r2:?} {h2:?} {at:?}"); primitive::cylinder(OpKey(2 + t as u128), r2, h2, &turn.then_after(&Rigid::translation(Vector3::new(at[0], at[1], at[2])))) }
            else { let w = [r * q.of(&f), r * q.of(&f), r * q.of(&f)]; let mut at = [0.0; 3]; for j in 0..3 { let top = if j == 2 && !["sphere", "tor"].contains(&kind.as_str()) { h } else { r }; at[j] = match q.k(8) { 0 | 1 => 0.0, 2 => -w[j], 3 | 4 => -w[j] / 2.0, 5 => top, 6 => top - w[j], _ => r * q.of(&[0.6, 0.75, -0.75, 0.25, 0.5]) }; } said += &format!(" box {w:?} {at:?}"); primitive::block(OpKey(2 + t as u128), w[0], w[1], w[2], &turn.then_after(&Rigid::translation(Vector3::new(at[0], at[1], at[2])))) };
            tools.push(b.unwrap().0);
        }
        let tl: Vec<Tool> = tools.iter().enumerate().map(|(j, b)| Tool { key: ToolKey(j as u128 + 1), body: b, place: Rigid::IDENTITY }).collect(); let mut out = String::new();
        for (name, o) in [("int", BooleanOp::Intersect), ("sub", BooleanOp::Subtract), ("uni", BooleanOp::Unite)] { match boolean(OpKey(99), o, &a, &tl) {
            Err(x) => out += &format!(" | {name} ERR {}", format!("{x:?}").replace("InvalidBoolean(", "").chars().take(34).collect::<String>().replace(' ', "")),
            Ok((c, _)) => { let mut h = 0u64; for v in c.vertices() { let p = c.vertex(v).unwrap().point; for x in [p.x, p.y, p.z] { h = (h ^ x.to_bits()).wrapping_mul(0x100_0000_01b3); } } out += &format!(" | {name} ok f{} e{} h{h:016x}", c.faces().count(), c.edges().count()); if weigh { out += &format!(" v{:?} c{}", vol(&c), check::check(&c).len()); } } } }
        if weigh { said += &format!(" va {:?}", vol(&a)); for b in &tools { said += &format!(" vt {:?}", vol(b)); } }
        println!("RV {fam} {kind} {i}{out} ## r{r:?} h{h:?}{said}");
    }
}
