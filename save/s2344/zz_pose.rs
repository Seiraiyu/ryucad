use super::*; use crate::geom::{Frame, Point3, UnitVector3, Vector3}; use ryukei_testkit::Lcg; use crate::primitive;
#[test] fn seeded() { let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
 let ten = |x: f64| crate::math::exp(x * core::f64::consts::LN_10);
 // (r, h, box, place in the cone's tip frame, whole pose, name)
 let mut cases: Vec<(f64,f64,[f64;3],Rigid,Rigid,String)> = vec![];
 for (r, hh) in [(0.001,0.002),(0.01,0.02),(0.1,0.2),(0.01,0.005),(0.01,0.1)] { let half = crate::math::atan2(r, hh);
  for k in -13..=13 { for ax in [UnitVector3::X, UnitVector3::Y] { for l in [0.05,0.1,0.2,0.3,0.4] { let lean = half * f64::from(k) / 10.0; let w = 4.0*(r+hh);
   cases.push((r,hh,[w,w,2.0*l], Rigid::rotation(ax, lean).then_after(&t(0.0,0.0,-l)), Rigid::IDENTITY, format!("grid r{r} h{hh} lean{k}/10 {} L{l}", if ax==UnitVector3::X {"X"} else {"Y"}))); } } } }
 if std::env::var("SLIM").is_ok() { cases.clear(); } for (r,hh) in [(0.0064,0.3045),(0.0041,0.2202),(0.0125,0.5),(0.002,0.05)] { for k in 0..12 { for l in [0.51,1.0,2.0,5.0,10.0,100.0] { let w = 4.0*(r+hh); cases.push((r,hh,[w,w,2.0*l], Rigid::rotation(UnitVector3::Z, f64::from(k)*0.5236+0.013).then_after(&t(0.0,0.0,-l)), Rigid::IDENTITY, format!("slim r{r} h{hh} turn{k} L{l}"))); } } }
 let n: u64 = std::env::var("N").map_or(8000, |x| x.parse().unwrap());
 for seed in 0..n { let mut g = Lcg::new(seed * 7919 + 77); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    let r = ten(-3.0 + 2.0 * u()); let ratio = ten(-1.0 + 2.7 * u()); let hh = r * ratio; if hh > 5.0 { continue; }
    let s = [0,1,2].map(|_| ten(-5.0 + 4.5 * u())); let under = s[2] * (1.3 * u() - 0.15);
    let turn = if u() < 0.4 { (4.0 * u()).floor() * core::f64::consts::FRAC_PI_2 } else { 6.3 * u() };
    let half = crate::math::atan2(1.0, ratio);
    let lean = match (8.0 * u()) as u32 { 0 => 0.0, 1 => 1e-6 * (u()-0.5), 2 => 1.2 * u(), 3 => half, _ => half * (2.8 * u() - 1.4) };
    let ax = if u() < 0.5 { UnitVector3::X } else { UnitVector3::Y };
    let off = if u() < 0.75 { 0.0 } else { ten(-10.0 + 6.0 * u()) }; let slide = if u() < 0.5 { 0.0 } else { -s[1] * u() };
    let whole = if u() < 0.5 { Rigid::IDENTITY } else { Rigid::from_frame(&Frame::new(Point3::new(u(), -u(), u()), Vector3::new(u(), u(), 0.2), Vector3::new(1.0, -u(), 0.3)).unwrap()) };
    let p = t(off,0.0,0.0).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&Rigid::rotation(ax, lean)).then_after(&t(0.0, slide, -under));
    cases.push((r,hh,s,p,whole,format!("seed{seed} r{r:.2e} ratio{ratio:.2} box{:.1e},{:.1e},{:.1e} under{under:.1e} turn{turn:.2} lean/half{:.2} off{off:.1e} slide{slide:.1e}",s[0],s[1],s[2],lean/half))); }
 let only: Option<std::collections::HashSet<usize>> = std::env::var("ONLY").ok().map(|f| std::fs::read_to_string(f).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect());
 let next = std::sync::atomic::AtomicUsize::new(0);
 std::thread::scope(|sc| { for _ in 0..1 { sc.spawn(|| { loop { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); let Some((r,hh,s,p,whole,name)) = cases.get(i) else { break };
   if only.as_ref().is_some_and(|o| !o.contains(&i)) { continue }
   
   let c = primitive::cone(OpKey(1), *r, *hh, &whole.then_after(&t(0.0,0.0,-hh))).unwrap().0; let b = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY).unwrap().0;
   let q = whole.then_after(p); println!("=== {i} {name}"); look(&c, &b, q); } }); } }); }
fn look(c: &Body, b: &Body, q: Rigid) {
  let tools = [Tool { key: ToolKey(1), body: b, place: q }]; let m = &Meter::free();
  let ops = place::operands(c, &tools).unwrap();
  let table = table::build_capped(&ops, table::Scope::Operands, None, None, None, m).unwrap();
  println!("marked {}", table.suspect.len());
  let pieces = crate::split::split_all(&ops, &table, m).unwrap();
  let classes = classify::classify(&ops, &table, &pieces, m).unwrap();
  let kept = select::select(BooleanOp::Unite, &pieces, &classes);
  let kept = build::enclosing_something(&ops, &table, kept);
  let built = build::build(&ops, &table, &kept, OpKey(100), m).unwrap();
  let (body, sources) = merged(OpKey(100), &ops, &table, &kept, built, m).unwrap();
  let edges = edges_from(&sources, |g| table.on_a_cone(&ops, g));
  println!("  vol {:?}", crate::measure::mass(&body, 1.0, &Default::default()).map(|m| m.volume));
  println!("  check {:?} ci {:?}", crate::check::check(&body), crate::check::check_intersections(&body).len());
  for ch in [1e-4, 1e-5, 1e-6] { let p = crate::mesh::MeshParams::new(ch, 0.5); print!("  mesh {ch:e} {:?}", crate::mesh::tessellate_in(&body, &p, m).map(|x| x.faults.len())); } println!();
  if let Some((f, g)) = crate::check::first_outline_fault(&body, &edges, m) { println!("  fault {f:?} {g:?}");
    for l in body.face_loops(f) { for fin in body.loop_fins(l) { let e = &body.edges[body.fins[fin].edge]; let (s, t) = (&body.vertices[e.start], &body.vertices[e.end]); println!("   {:?} {:?} tol {:.1e} {:?} t{:.1e} -> {:?} t{:.1e} len", body.fins[fin].edge, format!("{:?}", e.curve).split('(').next().unwrap(), e.tolerance.get(), s.point, s.tolerance.get(), t.point, t.tolerance.get()); } } }
}
