#![allow(warnings)]
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey};
mod j2; #[path = "turns/mod.rs"] mod turns; thread_local! { static AT: std::cell::Cell<usize> = std::cell::Cell::new(0); }
use ryukei::geom::{Curve, Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::{check, primitive}; use ryukei_testkit::Lcg;
fn go(op: ryukei::boolean::BooleanOp, t: &Body, b: &Body, p: Rigid) -> Result<Body, &'static str> {
    let n = match op { Subtract => "S", Intersect => "I", _ => "U" }; j2::tag(format!("{}{n}", AT.get()));
    let r = j2::jb(OpKey(9), op, t, &[Tool { key: ToolKey(1), body: b, place: p }]).map(|x| x.0);
    if let Ok(x) = &r { turns_in(&format!("{}{n}", AT.get()), x); }
    r.map_err(|e| { let s = format!("{e:?}"); if s.contains("NonManifold") { "NM" } else if s.contains("Uncertain") { "U" } else { "other" } }) }
/// Each spline edge's sharpest turn between neighbours at 8, 64, 512 and 4096 samples a span near it: a real bend smooths out, a turned tangent doesn't.
fn turns_in(tag: &str, x: &Body) { for e in x.edges() { let g = x.edge(e).unwrap(); let Some(Curve::Nurbs(c)) = x.curve(g.curve) else { continue }; let k = c.knots().flat();
  let ang = |a: f64, b: f64| { let (u, v) = (c.eval(a).d1, c.eval(b).d1); u.cross(v).length().atan2(u.dot(v)).to_degrees() };
  let mut worst = (0.0, 0.0, 0.0); let mut last = None; for w in k.windows(2).filter(|w| w[1] > w[0]) { for i in 0..8 { let t = w[0] + (w[1] - w[0]) * i as f64 / 8.0; if let Some(l) = last { let a = ang(l, t); if a > worst.0 { worst = (a, l, t); } } last = Some(t); } }
  if worst.0 < 90.0 { continue } let (mut a, mut b) = (worst.1, worst.2); let mut o = format!("{:.1}", worst.0); for _ in 0..6 { let m = (0..32).map(|i| { let f = |i: i32| a + (b - a) * i as f64 / 32.0; (ang(f(i), f(i + 1)), f(i), f(i + 1)) }).max_by(|p, q| p.0.total_cmp(&q.0)).unwrap(); o += &format!(" {:.2}", m.0); (a, b) = (m.1, m.2); }
  println!("TURN {tag} {e:?} at {a:e} of {:?} sharpest step, 32 times finer each: {o} degrees; radius {:.2e} m", c.domain(), 1.0 / { let v = c.eval(a); v.d1.cross(v.d2).length() / v.d1.length().powi(3) }); } }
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
 let part: (usize, usize) = std::env::var("PART").map_or((0, 1), |p| { let (a, b) = p.split_once('/').unwrap(); (a.parse().unwrap(), b.parse().unwrap()) });
 let only: Option<std::collections::HashSet<usize>> = std::env::var("ONLY").ok().map(|f| std::fs::read_to_string(f).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect());
 let next = std::sync::atomic::AtomicUsize::new(0);
 std::thread::scope(|sc| { for _ in 0..1 { sc.spawn(|| { loop { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); let Some((r,hh,s,p,whole,name)) = cases.get(i) else { break };
   if only.as_ref().is_some_and(|o| !o.contains(&i)) || i % part.1 != part.0 { continue }
   let Ok((c,_)) = primitive::cone(OpKey(1), *r, *hh, &whole.then_after(&t(0.0,0.0,-hh))) else { continue }; let Ok((b,_)) = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY) else { continue };
   AT.set(i); let q = whole.then_after(p); let mut bt = [0.0f64; 3]; let mut bk = 0; let x = [Subtract, Intersect, Unite].map(|op| { let s = std::time::Instant::now(); let r = go(op, &c, &b, q); bt[bk] = s.elapsed().as_secs_f64(); bk += 1; r }); for k in 0..3 { if let Err(e) = &x[k] { println!("MR {i}{} {e}", ["S","I","U"][k]); } }
   for (op, x) in ["S","I","U"].iter().zip(&x) { if let Ok(x) = x { println!("MB {i}{op} {:x} faces {}", h(x), x.faces().count()); } }
   println!("{name}"); } }); } }); }
