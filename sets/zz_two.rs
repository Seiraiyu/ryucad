#![allow(warnings)]
//! Two curved tools at once whose surfaces also cross each other inside the target, at ordinary sizes and places (#2760):
//! no size or place is chosen near a touch. Each result: refused, or built and held to the solids' own formulas by points.
//! PART/PARTS/N; ONLY=<seed> says the layout.
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::intersect::{Inclusion, point_in_body}; use ryukei::name::OpKey; use ryukei::{math, primitive, topo::Body}; use ryukei_testkit::Lcg;
type S = (Body, Box<dyn Fn(Point3) -> bool>, String, Point3);
fn make(kind: usize, key: u128, r: f64, h: f64) -> S { let id = Rigid::IDENTITY; let k = OpKey(key); let q = |p: Point3| (p.x * p.x + p.y * p.y).sqrt(); let c = Point3::new(0., 0., h / 2.);
 match kind { 0 => (primitive::sphere(k, r, &id).unwrap().0, Box::new(move |p| (p - Point3::ORIGIN).length() < r), format!("sphere {r:?}"), Point3::ORIGIN),
  1 => (primitive::cylinder(k, r, h, &id).unwrap().0, Box::new(move |p| q(p) < r && p.z > 0. && p.z < h), format!("cylinder {r:?} {h:?}"), c),
  2 => (primitive::cone(k, r, h, &id).unwrap().0, Box::new(move |p| p.z > 0. && q(p) < r * (1. - p.z / h)), format!("cone {r:?} {h:?}"), c),
  3 => (primitive::torus(k, r, 0.25 * r, &id).unwrap().0, Box::new(move |p| { let w = q(p) - r; (w * w + p.z * p.z).sqrt() < 0.25 * r }), format!("torus {r:?} {:?}", 0.25 * r), Point3::ORIGIN),
  _ => (primitive::block(k, r, r * 1.3, h, &id).unwrap().0, Box::new(move |p| p.x > 0. && p.x < r && p.y > 0. && p.y < r * 1.3 && p.z > 0. && p.z < h), format!("block {r:?} {:?} {h:?}", r * 1.3), Point3::new(r / 2., r * 0.65, h / 2.)) } }
#[test] fn two() { let g = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap()); let (part, parts, n, only) = (g("PART", 0), g("PARTS", 1), g("N", 6000), g("ONLY", u64::MAX));
 let mut seed = if only == u64::MAX { part } else { only }; while seed < n.max(if only == u64::MAX { 0 } else { only + 1 }) { let mut rng = Lcg::new(seed * 7349 + 53); let mut u = || (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64; let s = seed; seed += if only == u64::MAX { parts } else { u64::MAX - only };
  let r = 0.01 + 0.04 * u(); let tk = (5. * u()) as usize; let h = r * (0.8 + 1.7 * u()); let a = make(tk, 1, r, h); let mut desc = a.2.clone(); let mut t: Vec<(S, Rigid)> = vec![];
  for i in 0..2 { let kind = (4. * u()) as usize; let r2 = r * (0.3 + 1.4 * u()); let b = make(kind, 10 + i, r2, r2 * (0.8 + 2.5 * u()));
   // a turn about each axis (none for a third of the tools), and the tool's middle within the target's reach
   let turn = if u() < 0.33 { Rigid::IDENTITY } else { Rigid::rotation(UnitVector3::X, 6.28 * u()).then_after(&Rigid::rotation(UnitVector3::Y, 6.28 * u())) }; let mid = turn.apply_point(b.3);
   let to = a.3 + Vector3::new(2. * u() - 1., 2. * u() - 1., 2. * u() - 1.) * (1.2 * r); let v = to - mid; let place = turn.then_after(&Rigid::translation(v)); if only != u64::MAX { desc += &format!("; {} at {place:?}", b.2); } t.push((b, place)); }
  let inv = [t[0].1.inverse(), t[1].1.inverse()]; let at = |p: Point3| [(a.1)(p), (t[0].0.1)(inv[0].apply_point(p)), (t[1].0.1)(inv[1].apply_point(p))];
  let bx = a.0.faces().map(|f| ryukei::intersect::face_box(&a.0, f)).reduce(|x, y| x.union(&y)).unwrap(); let (lo, d) = (bx.min(), bx.max() - bx.min()); let mut q = Lcg::new(seed + 5); let mut w = || (q.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
  let pts: Vec<(Point3, [bool; 3])> = (0..1200).filter_map(|_| { let p = lo + Vector3::new((w() * 1.3 - 0.15) * d.x, (w() * 1.3 - 0.15) * d.y, (w() * 1.3 - 0.15) * d.z); let m = at(p); let e = 1e-6; let sure = [Vector3::new(e, 0., 0.), Vector3::new(0., e, 0.), Vector3::new(0., 0., e)].iter().all(|&v| at(p + v) == m && at(p - v) == m); sure.then_some((p, m)) }).collect();
  // the shape asked for: inside the target, points in both tools, in each alone and in neither
  let has = |m: [bool; 3]| pts.iter().filter(|p| p.1 == m).count() >= 3; if only == u64::MAX && !(has([true, true, true]) && has([true, true, false]) && has([true, false, true]) && has([true, false, false])) { continue; }
  let ts: Vec<Tool> = t.iter().enumerate().map(|(i, x)| Tool { key: ToolKey(i as u128 + 1), body: &x.0.0, place: x.1 }).collect(); let mut o = String::new(); let t0 = std::time::Instant::now();
  for (n, op) in [("S", Subtract), ("I", Intersect), ("U", Unite)] { o += &match boolean(OpKey(9), op, &a.0, &ts) { Err(e) => format!(" {n}:refused"), Ok((x, _)) => { let empty = x.faces().next().is_none(); let mut bad = 0;
    for (p, m) in &pts { let any = m[1] || m[2]; let want = match op { Subtract => m[0] && !any, Intersect => m[0] && any, _ => m[0] || any }; let got = !empty && matches!(point_in_body(&x, *p), Ok(Inclusion::Inside)); if got != want { bad += 1; } }
    format!(" {n}:{} f{} bad{bad} h{:x}", if bad == 0 { "RIGHT" } else { "WRONG" }, x.faces().count(), format!("{x:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3))) } }; }
  println!("TWO{s} t{tk}{o} | {} ms{}", t0.elapsed().as_millis(), if only == u64::MAX { String::new() } else { format!(" | {desc}") }); } println!("TWO-END {part}"); }
