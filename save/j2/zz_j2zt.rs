#[path = "j2/mod.rs"] mod j2;
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey; use ryukei::topo::Body; use ryukei::{check, primitive}; use ryukei_testkit::Lcg;
fn go(op: ryukei::boolean::BooleanOp, t: &Body, b: &Body, p: Rigid) -> Result<Body, &'static str> {
    j2::jb(OpKey(9), op, t, &[Tool { key: ToolKey(1), body: b, place: p }]).map(|x| x.0).map_err(|e| { let s = format!("{e:?}"); if s.contains("NonManifold") { "NM" } else if s.contains("Uncertain") { "U" } else { "other" } }) }
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-3), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value()) }
fn h(b: &Body) -> u64 { format!("{b:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)) }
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
 let only: Option<std::collections::HashSet<usize>> = std::env::var("ONLY").ok().map(|f| std::fs::read_to_string(f).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect());
 let next = std::sync::atomic::AtomicUsize::new(0);
 std::thread::scope(|sc| { for _ in 0..3 { sc.spawn(|| { loop { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); let Some((r,hh,s,p,whole,name)) = cases.get(i) else { break };
   if only.as_ref().is_some_and(|o| !o.contains(&i)) { continue }
   let Ok((c,_)) = primitive::cone(OpKey(1), *r, *hh, &whole.then_after(&t(0.0,0.0,-hh))) else { continue }; let Ok((b,_)) = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY) else { continue };
   let q = whole.then_after(p); let x = [Subtract, Intersect, Unite].map(|op| { j2::tag(format!("P{i} {op:?}")); go(op, &c, &b, q) });
   let tag = |x: &Result<Body, &'static str>| match x { Err(e) => e.to_string(), Ok(b) => format!("ok{}{}", if check::check(b).is_empty() { "" } else { "INVALID" }, b.faces().count()) };
   let v = if only.is_some() { let v: Vec<f64> = x.iter().map(|x| x.as_ref().map_or(f64::NAN, vol)).collect(); let (vc,vb) = (vol(&c), s[0]*s[1]*s[2]); let inv = p.inverse(); let (nr,nz,nt) = (24, 60, 96); let mut inside = 0.0; let mut all = 0.0; for iz in 0..nz { let z = (iz as f64 + 0.5) / nz as f64; for ir in 0..nr { let rr = (ir as f64 + 0.5) / nr as f64; for it in 0..nt { let th = (it as f64 + 0.37) / nt as f64 * std::f64::consts::TAU; let w = z*z*rr; all += w; let pt = inv.apply_point(Point3::new(r*z*rr*ryukei::math::cos(th), r*z*rr*ryukei::math::sin(th), -hh*z)); if pt.x > 0.0 && pt.x < s[0] && pt.y > 0.0 && pt.y < s[1] && pt.z > 0.0 && pt.z < s[2] { inside += w; } } } } let mut ti = inside / all * vc; if vb < vc { let mut n = 0u32; for i in 0..40 { for j in 0..40 { for k in 0..40 { let g = |x: i32, l: f64| (f64::from(x) + 0.5) / 40.0 * l; let pt = p.apply_point(Point3::new(g(i, s[0]), g(j, s[1]), g(k, s[2]))); if pt.z < 0.0 && pt.z > -hh && ryukei::math::hypot(pt.x, pt.y) < -pt.z * r / hh { n += 1; } } } } ti = f64::from(n) / 64000.0 * vb; } let truth = [vc - ti, ti, vc + vb - ti]; let mut far = String::new(); for k in 0..3 { if v[k].is_finite() && (v[k]-truth[k]).abs() > 0.05*vc.min(vb) + 1e-9*vc.max(vb) { far += &format!(" WRONG{k} {:.3} truth {:.3} of-small {:.1e}", (v[k]-if k==2 {vb} else {0.0})/vc, (truth[k]-if k==2 {vb} else {0.0})/vc, (v[k]-truth[k])/vc.min(vb)); } } format!(" cone {vc:e} box {vb:e} sub {:e} int {:e} uni {:e} s+i-c {:.1e} u-s-b {:.1e} u+i-c-b {:.1e}{far}", v[0],v[1],v[2],(v[0]+v[1]-vc)/vc,(v[2]-v[0]-vb)/vc,(v[2]+v[1]-vc-vb)/vc) } else { String::new() };
   println!("P {i} {} {} {} {:x} {:x} {:x} | {name}{v}", tag(&x[0]), tag(&x[1]), tag(&x[2]), x[0].as_ref().map_or(0,h), x[1].as_ref().map_or(0,h), x[2].as_ref().map_or(0,h)); } }); } }); }
