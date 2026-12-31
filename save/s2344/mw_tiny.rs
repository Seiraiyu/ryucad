#![allow(warnings)]
// Boxes from 50 nm to 30 um at a cone's tip: every result, one line, with what quadrature says is common.
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass}; use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::{check, primitive}; use ryukei_testkit::Lcg;
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-7), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value()) }
#[test] fn tiny() { let part: u64 = std::env::var("PART").unwrap().parse().unwrap(); let n: u64 = std::env::var("N").map_or(6000, |x| x.parse().unwrap());
 let ten = |x: f64| ryukei::math::exp(x * core::f64::consts::LN_10); let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
 for seed in [1860u64].into_iter() { let mut g = Lcg::new(seed * 6151 + 11); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
  let r = ten(-3.0 + 2.0*u()); let hh = r * ten(-1.5 + 3.5*u()); let w = ten(-7.3 + 2.8*u()); let s = [w*ten(u()-0.5), w*ten(u()-0.5), w*(1.0+u())*ten(1.5*u()*u())];
  let under = s[2]*(0.05+0.9*u()); let half = ryukei::math::atan2(r, hh);
  let turn = if u()<0.4 {0.0} else {6.28*u()}; let lean = if u()<0.5 {0.0} else {half*(2.4*u()-1.2)}; let (dx,dy) = if u()<0.4 {(0.0,0.0)} else {(-s[0]*u(), if u()<0.5 {0.0} else {-s[1]*u()})};
  let p = t(dx,dy,0.0).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&Rigid::rotation(UnitVector3::X, lean)).then_after(&t(0.0,0.0,-under));
  let c = primitive::cone(OpKey(1), r, hh, &t(0.0,0.0,-hh)).unwrap().0; let b = match primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY) { Ok(b) => b.0, _ => continue };
  { use ryukei::intersect::*; let ib = |q: Point3| [q.x, s[0]-q.x, q.y, s[1]-q.y, q.z, s[2]-q.z].into_iter().fold(f64::INFINITY, f64::min); let slant = (1.0+(hh/r)*(hh/r)).sqrt();
   let ic = |q: Point3| { let w = p.apply_point(q); ((-w.z - (w.x*w.x+w.y*w.y).sqrt()*hh/r)/slant).min(w.z+hh) }; let mut g2 = Lcg::new(seed+3); let mut v = || (g2.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
   let mut pts = vec![]; for _ in 0..4000 { let f = |l: f64, a: f64| l*(1.4*a-0.2); let q = Point3::new(f(s[0],v()), f(s[1],v()), f(s[2],v())); if ib(q).abs() > 2e-8 && ic(q).abs() > 2e-8 { pts.push(q); } }
   for (n, op) in [("S",Subtract),("I",Intersect),("U",Unite)] { if let Ok((x,_)) = boolean(OpKey(9), op, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) { let (mut bad, mut unsure, mut both) = (0,0,0); let empty = x.faces().next().is_none(); for &q in &pts { let (i, j) = (ib(q) > 0.0, ic(q) > 0.0); both += usize::from(i && j); let want = match op { Subtract => j && !i, Intersect => i && j, _ => i || j }; match if empty { Ok(Inclusion::Outside) } else { point_in_body(&x, p.apply_point(q)) } { Ok(Inclusion::Inside) => { if !want { bad += 1; wind(&x, p.apply_point(q), ib(q), ic(q)); } }, Ok(Inclusion::Outside) => { if want { bad += 1; wind(&x, p.apply_point(q), ib(q), ic(q)); } }, _ => unsure += 1 } } println!("PTS T{seed}{n} bad {bad} unsure {unsure} of {} common {both}", pts.len()); } } continue; }
  if std::env::var("EXACT").is_ok() { if ![3833,5383].contains(&seed) { continue } println!("EXACT T{seed} r {r:?} h {hh:?} s {s:?} turn {turn:?} lean {lean:?} dx {dx:?} dy {dy:?} under {under:?}"); } let m = 60; let mut hit = 0usize; for i in 0..m { for j in 0..m { for k in 0..m { let f = |i: usize, l: f64| l*(i as f64+0.5)/m as f64; let q = p.apply_point(Point3::new(f(i,s[0]),f(j,s[1]),f(k,s[2]))); if q.z < 0.0 && q.z > -hh && (q.x*q.x+q.y*q.y).sqrt() < -q.z*r/hh { hit += 1; } } } }
  let common = s[0]*s[1]*s[2]*hit as f64/(m*m*m) as f64; let mut o = String::new();
  for (n, op) in [("S",Subtract),("I",Intersect),("U",Unite)] { o += &match boolean(OpKey(9), op, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) {
    Ok((x,_)) => { let h = format!("{x:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)); format!(" {n}:OK f{} c{} v{:.4} h{h:x}", x.faces().count(), check::check(&x).len() + check::check_intersections(&x).len()*10, if n=="I" { vol(&x)/common } else { 0.0 }) }
    Err(e) => { let e = format!("{e:?}"); format!(" {n}:{}", e.split(|c: char| !c.is_alphanumeric()).next().unwrap()) } }; }
  let mut mf = String::new(); for (n, op) in [("S",Subtract),("I",Intersect),("U",Unite)] { if let Ok((x,_)) = boolean(OpKey(9), op, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) { if x.faces().next().is_some() { use ryukei::mesh::*; let ext = if n=="I" { w } else { r+hh }; let k = tessellate(&x, &MeshParams::new((ext*1e-2).max(1e-7), 0.5)).map_or(9, |m| m.faults.len()); if k > 0 { mf += &format!(" {n}{k}"); } } } }
  println!("T{seed}{o} | r{r:.2e} h{hh:.2e} s{:.1e},{:.1e},{:.1e} under{under:.1e} lean/half{:.2} mesh[{mf}] common/box {:.2e}", s[0],s[1],s[2],lean/half, hit as f64/(m*m*m) as f64); } }

fn wind(x: &Body, w: Point3, ib: f64, ic: f64) { use ryukei::mesh::*; use ryukei::intersect::*;
 for ch in [1e-6, 1e-7] { match tessellate(x, &MeshParams::new(ch, 0.5)) { Ok(m) => { let mut sum = 0.0; let mut n = 0; for t in m.welded_triangles() { n += 1; let [a,b,c]: [Vector3;3] = t.map(|i| m.positions[i as usize] - w); let (la,lb,lc) = (a.length(),b.length(),c.length()); sum += 2.0*ryukei::math::atan2(a.cross(b).dot(c), la*lb*lc + a.dot(b)*lc + b.dot(c)*la + c.dot(a)*lb); }
  println!("PTS WIND box {ib:.2e} cone {ic:.2e} chord {ch:e} faults {} triangles {n} winding {:.5}", m.faults.len(), sum/(4.0*core::f64::consts::PI)); } Err(e) => println!("PTS WIND {e:?}") } }
 let mut c = [0; 3]; for i in 0..200 { let d = Vector3::new(((i*37)%200) as f64-99.5, ((i*71)%200) as f64-99.5, ((i*13)%200) as f64-99.5) * 1e-11; match point_in_body(x, w + d) { Ok(Inclusion::Inside) => c[0]+=1, Ok(Inclusion::Outside) => c[1]+=1, _ => c[2]+=1 } } println!("PTS WIND within 2 nm: inside/outside/unsure {c:?}"); }
