#![allow(warnings)]
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::{check, primitive}; use ryukei_testkit::Lcg;
fn go(op: ryukei::boolean::BooleanOp, t: &Body, b: &Body, p: Rigid) -> Result<Body, &'static str> {
    boolean(OpKey(9), op, t, &[Tool { key: ToolKey(1), body: b, place: p }]).map(|x| x.0).map_err(|e| { let s = format!("{e:?}"); if s.contains("NonManifold") { "NM" } else if s.contains("Uncertain") { "U" } else { "other" } }) }
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-3), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value()) }
fn h(b: &Body) -> u64 { format!("{b:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)) }
fn feat(x: &Body) -> String { use ryukei::geom::Surface; let mut o = String::new();
 for f in x.faces() { let s = x.surface(x.face(f).unwrap().surface).unwrap(); if !matches!(s, Surface::Cone(_)) { continue }
  let d = s.domain()[1]; let v0 = if d[0].is_finite() { d[0] } else { d[1] }; let a = s.point(0.0, v0);
  let (mut lone, mut near, mut gap, mut tol, mut circ) = (0, f64::INFINITY, 0.0f64, 0.0f64, 0.0f64);
  for l in x.face_loops(f) { if let Some(v) = x.loop_(l).unwrap().vertex { if x.vertex(v).unwrap().point.distance(a) <= 1e-8 { lone += 1; } continue }
   for q in x.loop_fins(l) { let e = x.edge(x.fin(q).unwrap().edge).unwrap(); let c = x.curve(e.curve).unwrap(); for (v, t) in [(e.start, e.interval[0]), (e.end, e.interval[1])] { let v = x.vertex(v).unwrap(); let dv = v.point.distance(a);
     if dv < near { near = dv; tol = v.tolerance.get(); let (_, w) = s.project(v.point).param; circ = s.point(0.0, w).distance(s.point(core::f64::consts::PI, w)) / 2.0; } if dv < 1e-4 { gap = gap.max(c.point(t).distance(a)); } } } }
  o += &format!(" [{lone} {near:e} {gap:e} {tol:e} {circ:e}]"); } o }
#[test] fn seeded() { let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
 let ten = |x: f64| ryukei::math::exp(x * core::f64::consts::LN_10);
 // (r, h, box, place in the cone's tip frame, whole pose, name)
 let mut cases: Vec<(f64,f64,[f64;3],Rigid,Rigid,String)> = vec![];
 for (r, hh) in [(0.001,0.002),(0.01,0.02),(0.1,0.2),(0.01,0.005),(0.01,0.1)] { let half = ryukei::math::atan2(r, hh);
  for k in -13..=13 { for ax in [UnitVector3::X, UnitVector3::Y] { for l in [0.05,0.1,0.2,0.3,0.4] { let lean = half * f64::from(k) / 10.0; let w = 4.0*(r+hh);
   cases.push((r,hh,[w,w,2.0*l], Rigid::rotation(ax, lean).then_after(&t(0.0,0.0,-l)), Rigid::IDENTITY, format!("grid r{r} h{hh} lean{k}/10 {} L{l}", if ax==UnitVector3::X {"X"} else {"Y"}))); } } } }
 if std::env::var("SLIM").is_ok() { cases.clear(); } for (r,hh) in [(0.0064,0.3045),(0.0041,0.2202),(0.0125,0.5),(0.002,0.05)] { for k in 0..12 { for l in [0.51,1.0,2.0,5.0,10.0,100.0] { let w = 4.0*(r+hh); cases.push((r,hh,[w,w,2.0*l], Rigid::rotation(UnitVector3::Z, f64::from(k)*0.5236+0.013).then_after(&t(0.0,0.0,-l)), Rigid::IDENTITY, format!("slim r{r} h{hh} turn{k} L{l}"))); } } }
 let n: u64 = std::env::var("N").map_or(8000, |x| x.parse().unwrap());
 for seed in 0..n { let mut g = Lcg::new(seed * 7919 + 77); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    let r = ten(-3.0 + 2.0 * u()); let ratio = ten(-1.0 + 2.7 * u()); let hh = r * ratio; if hh > 5.0 { continue; }
    let s = [0,1,2].map(|_| ten(-5.0 + 4.5 * u())); let under = s[2] * (1.3 * u() - 0.15);
    let turn = if u() < 0.4 { (4.0 * u()).floor() * core::f64::consts::FRAC_PI_2 } else { 6.3 * u() };
    let half = ryukei::math::atan2(1.0, ratio);
    let lean = match (8.0 * u()) as u32 { 0 => 0.0, 1 => 1e-6 * (u()-0.5), 2 => 1.2 * u(), 3 => half, _ => half * (2.8 * u() - 1.4) };
    let ax = if u() < 0.5 { UnitVector3::X } else { UnitVector3::Y };
    let off = if u() < 0.75 { 0.0 } else { ten(-10.0 + 6.0 * u()) }; let slide = if u() < 0.5 { 0.0 } else { -s[1] * u() };
    let whole = if u() < 0.5 { Rigid::IDENTITY } else { Rigid::from_frame(&Frame::new(Point3::new(u(), -u(), u()), Vector3::new(u(), u(), 0.2), Vector3::new(1.0, -u(), 0.3)).unwrap()) };
    let p = t(off,0.0,0.0).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&Rigid::rotation(ax, lean)).then_after(&t(0.0, slide, -under));
    cases.push((r,hh,s,p,whole,format!("seed{seed} r{r:.2e} ratio{ratio:.2} box{:.1e},{:.1e},{:.1e} under{under:.1e} turn{turn:.2} lean/half{:.2} off{off:.1e} slide{slide:.1e}",s[0],s[1],s[2],lean/half))); }
 let base = cases.len(); println!("BASE {base}");
 { let cones = [(0.0025, 0.1), (0.002, 0.05), (0.0041, 0.2202), (0.01, 0.1), (0.0064, 0.3045), (0.0125, 0.5), (0.02, 0.02), (0.05, 0.01)];
  for i in 0..8*6*48usize { let (r,hh) = cones[i%8]; let l = [0.51,1.0,2.0,0.3,5.0,0.05][i/8%6]; let turn = (i/48) as f64 * core::f64::consts::PI / 24.0; let w = 4.0*(r+hh);
   let lean = [0.0,0.4,-0.9,0.0][(i/8+i/48+i%8)%4]; cases.push((r,hh,[w,w,2.0*l], Rigid::rotation(UnitVector3::Z, turn).then_after(&Rigid::rotation(UnitVector3::X, lean*ryukei::math::atan2(r,hh))).then_after(&t(0.0,0.0,-l)), Rigid::IDENTITY, format!("turned r{r} h{hh} l{l} turn{turn:.3} lean{lean}"))); } }
 let set = std::env::var("SET").unwrap_or_default();
 if set == "old" { cases.truncate(base); } if set == "turned" { cases.drain(..base); }
 if set == "held" { cases.clear(); let mut g = Lcg::new(20261230); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
  for i in 0..2400usize {
   let r = ten(-3.0 + 1.9 * u()); let ratio = ten(-0.8 + 2.5 * u()); let hh = (r * ratio).min(2.0); let half = ryukei::math::atan2(r, hh);
   let turn = core::f64::consts::TAU * u();
   let lean = match i % 4 { 0 | 1 => 0.0, 2 => half * (2.6 * u() - 1.3), _ => 0.5 * (u() - 0.5) };
   let ax = if u() < 0.5 { UnitVector3::X } else { UnitVector3::Y };
   let off = |x: f64, y: f64| match (x * 5.0) as u32 { 0..=2 => 0.0, 3 => ten(-10.0 + 3.0 * y), _ => ten(-7.0 + 4.0 * y) };
   let (dx, dy) = (off(u(), u()), off(u(), u()));
   let w = 4.0 * (r + hh); let l = hh * ten(-0.7 + 2.0 * u());
   let whole = if u() < 0.6 { Rigid::IDENTITY } else { Rigid::from_frame(&Frame::new(Point3::new(u(), -u(), u()), Vector3::new(u(), u(), 0.2), Vector3::new(1.0, -u(), 0.3)).unwrap()) };
   let p = t(dx, dy, 0.0).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&Rigid::rotation(ax, lean)).then_after(&t(0.0, 0.0, -l));
   cases.push((r, hh, [w, w * (0.3 + 0.7 * u()), 2.0 * l], p, whole, format!("held r{r} h{hh} turn{turn} lean{lean} off{dx},{dy} l{l}"))); } }

 use ryukei::intersect::{Inclusion, point_in_body};
 let only: std::collections::HashSet<String> = std::fs::read_to_string(std::env::var("ONLY").unwrap()).unwrap().split_whitespace().map(|x| x.to_string()).collect();
 for (i, (r,hh,s,p,whole,name)) in cases.iter().enumerate() {
  let ops: Vec<_> = [("S",Subtract),("I",Intersect),("U",Unite)].into_iter().filter(|(o,_)| only.contains(&format!("{i}{o}"))).collect(); if ops.is_empty() { continue }
  let (r,hh) = (*r,*hh); if std::env::var("EXACT").is_ok() { let q = p.apply_point(Point3::ORIGIN); let e = [Vector3::new(1.0,0.0,0.0), Vector3::new(0.0,1.0,0.0)].map(|v| p.apply_vector(v)); println!("EXACT {i} r {r:?} h {hh:?} s {s:?} o {q:?} x {:?} y {:?} whole {whole:?}", e[0], e[1]); } let slant = (1.0 + (hh/r)*(hh/r)).sqrt();
  let c = primitive::cone(OpKey(1), r, hh, &whole.then_after(&t(0.0,0.0,-hh))).unwrap().0; let b = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY).unwrap().0;
  // Signed clearances, positive inside, of a point in the block's own frame.
  let ib = |q: Point3| [q.x, s[0]-q.x, q.y, s[1]-q.y, q.z, s[2]-q.z].into_iter().fold(f64::INFINITY, f64::min);
  let ic = |q: Point3| { let w = p.apply_point(q); let rho = (w.x*w.x+w.y*w.y).sqrt(); ((-w.z - rho*hh/r)/slant).min(w.z+hh) };
  let mut g = Lcg::new(i as u64 + 5); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64; let inv = p.inverse();
  let mut pts = vec![]; 
  for k in 0..std::env::var("K").map_or(4000, |k| k.parse().unwrap()) { let q = match k % 4 {
     0 => { let z = -hh*u(); let (a, rho) = (6.283185307179586*u(), r*(-z/hh)*u().sqrt()); inv.apply_point(Point3::new(rho*a.cos(), rho*a.sin(), z)) }
     1 => Point3::new(s[0]*u(), s[1]*u(), s[2]*u()),
     2 => { let z = -hh*ten(-6.0*u()); let a = 6.283185307179586*u(); let d = ten(-7.3+4.0*u())*if u()<0.5 {1.0} else {-1.0}; let rho = (r*(-z/hh)+d).max(0.0); inv.apply_point(Point3::new(rho*a.cos(), rho*a.sin(), z)) }
     _ => { let f = |l: f64, a: f64, b: f64| { let d = ten(-7.3+4.0*b).min(l*0.4); if a < 0.35 {d} else if a < 0.7 {l-d} else if a < 0.8 {-d} else {l*b} }; Point3::new(f(s[0],u(),u()), f(s[1],u(),u()), f(s[2],u(),u())) } };
   let (x,y) = (ib(q), ic(q)); if x.abs() > 4e-8 && y.abs() > 4e-8 { pts.push((q, x>0.0, y>0.0)); } }
  let place = whole.then_after(p); let (vc, vb) = (vol(&c), vol(&b));
  let vi = go(Intersect,&c,&b,place).map(|x| vol(&x)).ok();
  for (o, op) in ops { let x = match go(op, &c, &b, place) { Ok(x) => x, Err(e) => { println!("JUDGE {i}{o} REFUSED {e} | {name}"); continue } }; let empty = x.faces().next().is_none();
   let (mut bad, mut unsure, mut ins, mut first) = (0,0,0,String::new());
   for &(q, inb, inc) in &pts { let want = match op { Subtract => inc && !inb, Intersect => inc && inb, _ => inc || inb }; ins += usize::from(want);
     match if empty { Ok(Inclusion::Outside) } else { point_in_body(&x, place.apply_point(q)) } { Ok(Inclusion::Inside) => if !want { bad += 1; { first += &format!(" ({:.4e},{:.4e},{:.4e}) b{:.1e} c{:.1e};", q.x,q.y,q.z, ib(q), ic(q)); } }, Ok(Inclusion::Outside) => if want { bad += 1; { first += &format!(" ({:.4e},{:.4e},{:.4e}) b{:.1e} c{:.1e};", q.x,q.y,q.z, ib(q), ic(q)); } }, _ => unsure += 1 } }
   if std::env::var("DUMP").is_ok() { for f in x.faces() { let fc = x.face(f).unwrap(); println!("F{} {}", f.index(), format!("{:?}", x.surface(fc.surface).unwrap()).chars().take(8).collect::<String>()); for l in x.face_loops(f) { for q in x.loop_fins(l) { let e = x.edge(x.fin(q).unwrap().edge).unwrap(); let c = x.curve(e.curve).unwrap(); let back = whole.then_after(p).inverse(); let w = |v| { let v = x.vertex(v).unwrap(); let y = back.apply_point(v.point); format!("({:.6e} {:.6e} {:.6e})t{:.1e}", y.x, y.y, y.z, v.tolerance.get()) }; println!("   E{} {} {} -> {} tol {:.1e}", x.fin(q).unwrap().edge.index(), format!("{c:?}").chars().take(6).collect::<String>(), w(e.start), w(e.end), e.tolerance.get()); } if let Some(v) = x.loop_(l).unwrap().vertex { println!("   lone {:?}", x.vertex(v).unwrap().tolerance.get()); } } } }
   let v = vol(&x); let off = vi.map(|vi| match op { Subtract => (v + vi - vc)/vc, Unite => (v + vi - vc - vb)/(vc+vb), _ => 0.0 });
   let faults = { use ryukei::mesh::{tessellate, MeshParams}; let ext = (r+hh).min(s[0].max(s[1]).max(s[2])); if empty { "[]".to_string() } else { [1e-3, 1e-2].map(|k| tessellate(&x, &MeshParams::new((ext*k).max(1e-7), 0.5)).map_or_else(|e| format!("{e:?}"), |m| format!("{:?}", m.faults))).join("").replace("[][]", "[]") } }; println!("MESH {i}{o} {faults}"); println!("JUDGE {i}{o} bad {bad} unsure {unsure} of {} ({ins} in) vol {v:.6e} off {off:?} check {} cross {:?} | {name} | {first}", pts.len(), check::check(&x).len(), check::check_intersections(&x)); } } }
