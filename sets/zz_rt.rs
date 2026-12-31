#![allow(warnings)]
// Boxes from 50 nm to 30 um at a cone's tip: every result, one line, with what quadrature says is common.
#[path = "turns/pm.rs"] mod pm; use pm::Pm as _;
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey};
#[path = "turns/mod.rs"] mod turns; use turns::boolean;
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass}; use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::{check, primitive}; use ryukei_testkit::Lcg;
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-7), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value()) }
#[test] fn tiny() { let part: u64 = std::env::var("PART").unwrap().parse().unwrap(); let n: u64 = std::env::var("N").map_or(6000, |x| x.parse().unwrap());
 let ten = |x: f64| ryukei::math::exp(x * core::f64::consts::LN_10); let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
 for seed in (part + std::env::var("FROM").map_or(0, |x| x.parse::<u64>().unwrap())..n).step_by(6) { let mut g = Lcg::new(seed * 6151 + 11); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
  let r = ten(-3.0 + 2.0*u()); let hh = r * ten(-1.5 + 3.5*u()); let w = ten(-7.3 + 2.8*u()); let s = [w*ten(u()-0.5), w*ten(u()-0.5), w*(1.0+u())*ten(1.5*u()*u())];
  let under = s[2]*(0.05+0.9*u()); let half = ryukei::math::atan2(r, hh);
  let turn = if u()<0.4 {0.0} else {6.28*u()}; let lean = if u()<0.5 {0.0} else {half*(2.4*u()-1.2)}; let (dx,dy) = if u()<0.4 {(0.0,0.0)} else {(-s[0]*u(), if u()<0.5 {0.0} else {-s[1]*u()})};
  let kind = seed / 6 % 5; let (c, at, n) = match kind { 0 | 1 => { let n = Vector3::new(0.6, 0.0, 0.8); (primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0, Point3::ORIGIN + n * r, n) }, 2 => { let n = Vector3::new(0.8, 0.6, 0.0); (primitive::cylinder(OpKey(1), r, 4.0 * r, &t(0.0,0.0,-2.0*r)).unwrap().0, Point3::ORIGIN + n * r, n) }, k => { let e = Vector3::new(0.8, 0.6, 0.0); let n = if k == 3 { e * 0.6 + Vector3::new(0.0,0.0,0.8) } else { e * -0.8 + Vector3::new(0.0,0.0,0.6) }; (primitive::torus(OpKey(1), r, 0.3 * r, &Rigid::IDENTITY).unwrap().0, Point3::ORIGIN + e * r + n * (0.3 * r), n) } };
  let inside = |q: Point3| match kind { 0 | 1 => (q - Point3::ORIGIN).length() < r, 2 => q.x.phypot(q.y) < r, _ => (q.x.phypot(q.y) - r).phypot(q.z) < 0.3 * r };
  let tilt = if u() < 0.4 { 0.0 } else { 1.5 * u() }; let p = Rigid::from_frame(&ryukei::geom::Frame::new(at, n, n.cross(Vector3::new(0.36, -0.48, 0.8))).unwrap()).then_after(&Rigid::rotation(UnitVector3::X, tilt)).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&t(dx, dy, -under));
  let b = match primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY) { Ok(b) => b.0, _ => continue };
  if std::env::var("EXACT").is_ok() { if ![3833,5383].contains(&seed) { continue } println!("EXACT T{seed} r {r:?} h {hh:?} s {s:?} turn {turn:?} lean {lean:?} dx {dx:?} dy {dy:?} under {under:?}"); } let m = 60; let mut hit = 0usize; for i in 0..m { for j in 0..m { for k in 0..m { let f = |i: usize, l: f64| l*(i as f64+0.5)/m as f64; let q = p.apply_point(Point3::new(f(i,s[0]),f(j,s[1]),f(k,s[2]))); if inside(q) { hit += 1; } } } }
  let common = s[0]*s[1]*s[2]*hit as f64/(m*m*m) as f64; let mut o = String::new();
  for (n, op) in [("S",Subtract),("I",Intersect),("U",Unite)] { o += &match boolean(OpKey(9), op, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) {
    Ok((x,_)) => { let h = format!("{x:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)); format!(" {n}:OK f{} c{} v{:.4} h{h:x}", x.faces().count(), check::check(&x).len() + check::check_intersections(&x).len()*10, if n=="I" { vol(&x)/common } else { 0.0 }) }
    Err(e) => { let e = format!("{e:?}"); format!(" {n}:{}", e.split(|c: char| !c.is_alphanumeric()).next().unwrap()) } }; }
  let mut mf = String::new(); for (n, op) in [("S",Subtract),("I",Intersect),("U",Unite)] { if let Ok((x,_)) = boolean(OpKey(9), op, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) { if x.faces().next().is_some() { use ryukei::mesh::*; let ext = if n=="I" { w } else { r+hh }; let k = tessellate(&x, &MeshParams::new((ext*1e-2).max(1e-7), 0.5)).map_or(9, |m| m.faults.len()); if k > 0 { mf += &format!(" {n}{k}"); } } } }
  println!("T{seed}k{kind}{o} | r{r:.2e} h{hh:.2e} s{:.1e},{:.1e},{:.1e} under{under:.1e} lean/half{:.2} mesh[{mf}] common/box {:.2e}", s[0],s[1],s[2],lean/half, hit as f64/(m*m*m) as f64); } }
