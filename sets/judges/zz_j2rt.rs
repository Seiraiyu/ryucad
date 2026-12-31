#![allow(warnings)]
#[path = "turns/pm.rs"] mod pm; use pm::Pm as _;
#[path = "j2/mod.rs"] mod j2;
// Boxes from 50 nm to 30 um at a cone's tip: every result, one line, with what quadrature says is common.
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass}; use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::{check, primitive}; use ryukei_testkit::Lcg;
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-7), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value()) }
#[test] fn tiny() { let part: u64 = std::env::var("PART").unwrap().parse().unwrap(); let n: u64 = std::env::var("N").map_or(6000, |x| x.parse().unwrap());
 let ten = |x: f64| ryukei::math::exp(x * core::f64::consts::LN_10); let list: std::collections::BTreeSet<u64> = std::fs::read_to_string(std::env::var("LIST").unwrap()).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect(); let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
 for seed in (part + std::env::var("FROM").map_or(0, |x| x.parse::<u64>().unwrap())..n).step_by(1) { if !list.contains(&seed) { continue } let mut g = Lcg::new(seed * 6151 + 11); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
  let r = ten(-3.0 + 2.0*u()); let hh = r * ten(-1.5 + 3.5*u()); let w = ten(-7.3 + 2.8*u()); let s = [w*ten(u()-0.5), w*ten(u()-0.5), w*(1.0+u())*ten(1.5*u()*u())];
  let under = s[2]*(0.05+0.9*u()); let half = ryukei::math::atan2(r, hh);
  let turn = if u()<0.4 {0.0} else {6.28*u()}; let lean = if u()<0.5 {0.0} else {half*(2.4*u()-1.2)}; let (dx,dy) = if u()<0.4 {(0.0,0.0)} else {(-s[0]*u(), if u()<0.5 {0.0} else {-s[1]*u()})};
  let kind = seed / 6 % 5; let (c, at, n) = match kind { 0 | 1 => { let n = Vector3::new(0.6, 0.0, 0.8); (primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0, Point3::ORIGIN + n * r, n) }, 2 => { let n = Vector3::new(0.8, 0.6, 0.0); (primitive::cylinder(OpKey(1), r, 4.0 * r, &t(0.0,0.0,-2.0*r)).unwrap().0, Point3::ORIGIN + n * r, n) }, k => { let e = Vector3::new(0.8, 0.6, 0.0); let n = if k == 3 { e * 0.6 + Vector3::new(0.0,0.0,0.8) } else { e * -0.8 + Vector3::new(0.0,0.0,0.6) }; (primitive::torus(OpKey(1), r, 0.3 * r, &Rigid::IDENTITY).unwrap().0, Point3::ORIGIN + e * r + n * (0.3 * r), n) } };
  let inside = |q: Point3| match kind { 0 | 1 => (q - Point3::ORIGIN).length() < r, 2 => q.x.phypot(q.y) < r, _ => (q.x.phypot(q.y) - r).phypot(q.z) < 0.3 * r };
  let tilt = if u() < 0.4 { 0.0 } else { 1.5 * u() }; let p = Rigid::from_frame(&ryukei::geom::Frame::new(at, n, n.cross(Vector3::new(0.36, -0.48, 0.8))).unwrap()).then_after(&Rigid::rotation(UnitVector3::X, tilt)).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&t(dx, dy, -under));
  let b = match primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY) { Ok(b) => b.0, _ => continue };
  let ip = p.inverse(); let ib = |w: Point3| { let q = ip.apply_point(w); q.x > 0.0 && q.y > 0.0 && q.z > 0.0 && q.x < s[0] && q.y < s[1] && q.z < s[2] };
  for (o, op) in [("S",Subtract),("I",Intersect),("U",Unite)] { let truth = |w: Point3| match op { Subtract => inside(w) && !ib(w), Intersect => inside(w) && ib(w), _ => inside(w) || ib(w) };
   let key = format!("T{seed}k{kind} {o}"); if !j2::wanted(&key) { continue } j2::tag(key); let Ok((x,_)) = j2::jb(OpKey(9), op, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) else { println!("J{seed} k{kind} {o} refused"); continue };
   let empty = x.faces().next().is_none(); let mut g = Lcg::new(77); let mut f = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64; let mut res = String::new(); let es = [1e-9, 1e-8, 2e-8, 5e-8, 1e-7]; let mut bad = [0; 5]; let mut sure = [0; 5];
   for _ in 0..20000 { let w = p.apply_point(Point3::new(s[0]*(1.3*f()-0.15), s[1]*(1.3*f()-0.15), s[2]*(1.3*f()-0.15))); let t = truth(w); let mut got = None; for (k, &e) in es.iter().enumerate() { if [Vector3::new(e, 0., 0.), Vector3::new(0., e, 0.), Vector3::new(0., 0., e)].iter().any(|&q| truth(w + q) != t || truth(w + q * -1.0) != t) { break; } sure[k] += 1; let y = got.get_or_insert_with(|| if empty { Some(false) } else { match ryukei::intersect::point_in_body(&x, w) { Ok(ryukei::intersect::Inclusion::Inside) => Some(true), Ok(ryukei::intersect::Inclusion::Outside) => Some(false), _ => None } }); if y.is_some_and(|y| y != t) { bad[k] += 1; } } }
   println!("J{seed} k{kind} {o} f{} bad at margins 1,10,20,50,100 nm: {bad:?} of {sure:?}  r{r:.2e} s{:.1e},{:.1e},{:.1e} under{under:.1e}", x.faces().count(), s[0], s[1], s[2]); } } }
