#![allow(warnings)]
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::measure::*; use ryukei::name::OpKey; use ryukei::primitive; use ryukei::topo::Body; use ryustep::{ReadOptions, read};
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-2), ..MassOptions::default() }).map_or(f64::NAN, |x| x.volume.value()) }
#[test] fn census() { let file = std::env::var("FILE").unwrap(); let short = file.rsplit('/').next().unwrap().to_string();
 let m = read(&std::fs::read(&file).unwrap(), &ReadOptions { key: OpKey(5), heal: Default::default() }).unwrap();
 for (bi, r) in m.bodies.iter().enumerate() { let Ok(x) = r.result.as_ref() else { println!("CEN {short} b{bi} not read"); continue }; let b = &x.0; if b.kind() != ryukei::topo::BodyKind::Solid { println!("CEN {short} b{bi} not solid"); continue; }
  let (mut all, mut tol, mut line) = (0, 0, vec![]); let mut worst = 0.0f64;
  for e in b.edges() { let ed = b.edge(e).unwrap(); all += 1; let t = ed.tolerance.get(); if t <= 1.05e-8 { continue; } tol += 1; worst = worst.max(t);
   if !matches!(b.curve(ed.curve).unwrap(), Curve::Line(_)) { continue; }
   let fs: Vec<_> = b.faces().filter(|&f| b.face_loops(f).any(|l| b.loop_fins(l).any(|n| b.fin(n).unwrap().edge == e))).collect();
   if fs.len() == 2 && fs.iter().all(|&f| matches!(b.surface(b.face(f).unwrap().surface).unwrap(), Surface::Plane(_))) { let c = |v| b.vertex(v).unwrap().point; line.push((c(ed.start).distance(c(ed.end)), e, fs)); } }
  line.sort_by(|a, b| b.0.total_cmp(&a.0)); let v0 = vol(b); let mut out = std::collections::BTreeMap::<&str, usize>::new();
  for (len, e, fs) in line.iter().take(6) { let ed = b.edge(*e).unwrap(); let c = b.curve(ed.curve).unwrap(); let mid = c.point((ed.interval[0] + ed.interval[1]) / 2.0); let d = c.eval(ed.interval[0]).d1.normalize().unwrap(); let d = Vector3::from(d);
   let n = |f| { let Surface::Plane(p) = b.surface(b.face(f).unwrap().surface).unwrap() else { unreachable!() }; let q = p.frame().z(); Vector3::from(q) };
   // the drill's axis lies in the first face's plane, tilted 5 degrees from the edge, a radius to either side
   let r = len / 10.0; let nn = n(fs[0]); let i = nn.cross(d); let a = 5f64.to_radians(); let mut one = "";
   for side in [1.0, -1.0] { let ax = d * a.cos() + i * (side * a.sin()); let from = mid + i * (side * r) - ax * (len * 1.5); let Ok(fr) = Frame::new(from, ax, nn) else { continue }; let rod = primitive::cylinder(OpKey(40), r, 3.0 * len, &Rigid::from_frame(&fr)).unwrap().0;
    let what = match boolean(OpKey(9), Subtract, b, &[Tool { key: ToolKey(1), body: &rod, place: Rigid::IDENTITY }]) { Err(e) => "refused", Ok((x, _)) => { let v = vol(&x); if v == 0.0 { "EMPTY" } else if (v - v0).abs() < 1e-9 * v0 { "UNCUT" } else if v < v0 && v > v0 - vol(&rod) { "cut" } else { "ODD" } } };
    *out.entry(what).or_default() += 1; } }
  println!("CEN {short} b{bi} edges {all} tolerant {tol} worst {worst:.1e} straight-between-planes {} drills {out:?}", line.len()); } println!("CENEND {short}"); }
