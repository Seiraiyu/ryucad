#![allow(warnings)]
// Two real corners closing: a tiny third tool (60 nm to 5 um) nips the curve where the target's surface and a large tool's cross, so the three
// surfaces meet at two points 2 nm to 1 um apart. Main may refuse these; nothing may come out wrong, or be lost (#2760).
#[path = "j2/mod.rs"] mod j2;
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey}; use ryukei::geom::*; use ryukei::name::OpKey; use ryukei::{math, primitive}; use ryukei_testkit::Lcg;
fn unit(v: Vector3) -> Vector3 { v * (1.0 / v.length()) }
#[test] fn close() { let g = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap()); let (part, parts, n) = (g("PART", 0), g("PARTS", 8), g("N", 20000)); let list = std::env::var("J2LIST").is_ok();
 for seed in (part..n).step_by(parts as usize) { if list && !["S", "I", "U"].iter().any(|o| j2::wanted(&format!("C{seed} {o}"))) { continue }
  let mut rng = Lcg::new(seed * 7331 + 5); let mut u = || (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64; let id = Rigid::IDENTITY;
  let r = [0.002, 0.01, 0.04][(u() * 3.0) as usize]; let tk = (u() * 4.0) as usize; let th = u() * 6.28; let (s, c) = (math::sin(th), math::cos(th));
  // the target with its surface's point p and outward normal m there
  let (a, p, m) = match tk { 0 => (primitive::sphere(OpKey(1), r, &id), { let z = u() * 1.4 - 0.7; let q = (1.0 - z * z).sqrt(); Point3::new(r * q * c, r * q * s, r * z) }, { let z = 0.0; Vector3::new(0., 0., z) }),
   1 => (primitive::cylinder(OpKey(1), r, 2.0 * r, &id), Point3::new(r * c, r * s, r * (0.6 + 0.8 * u())), Vector3::new(c, s, 0.)),
   2 => (primitive::block(OpKey(1), 2.0 * r, 2.0 * r, 2.0 * r, &id), Point3::new(r * (0.6 + 0.8 * u()), r * (0.6 + 0.8 * u()), 2.0 * r), Vector3::new(0., 0., 1.)),
   _ => (primitive::torus(OpKey(1), r, r / 4.0, &id), { let w = u() * 6.28; let q = r + r / 4.0 * math::cos(w); Point3::new(q * c, q * s, r / 4.0 * math::sin(w)) }, Vector3::new(0., 0., 0.)) };
  let m = match tk { 0 => unit(p - Point3::ORIGIN), 3 => unit(p - Point3::new(r * c, r * s, 0.)), _ => m }; let Ok((a, _)) = a else { continue };
  // a large sphere or cylinder through p, its normal k at 30 to 150 degrees to m
  let any = unit(Vector3::new(u() - 0.5, u() - 0.5, u() - 0.5)); let e = unit(m.cross(any)); let f = m.cross(e); let al = 0.52 + 2.1 * u(); let k = m * math::cos(al) + e * math::sin(al); let br = r * (0.3 + 0.5 * u());
  let (b, bp) = if u() < 0.5 { (primitive::sphere(OpKey(2), br, &id), Rigid::translation(p - k * br - Point3::ORIGIN)) } else { let ax = unit(k.cross(any)); let fr = Rigid::rotation(UnitVector3::Z, 0.0); let z = Vector3::new(0., 0., 1.); let w = z.cross(ax); let rot = if w.length() < 1e-9 { fr } else { Rigid::rotation(w.normalize().unwrap(), math::atan2(w.length(), z.dot(ax))) }; (primitive::cylinder(OpKey(2), br, 2.0 * r, &id), Rigid::translation(p - k * br - ax * r - Point3::ORIGIN).then_after(&rot)) }; let Ok((b, _)) = b else { continue };
  // the tiny tool: its centre (or axis) off the curve so the curve's chord in it is d
  let dir = unit(m.cross(k)); let ti = 6e-8 * math::pow(80.0, u()); let d = (2e-9 * math::pow(500.0, u())).min(1.999 * ti); let h = (ti * ti - d * d / 4.0).sqrt(); let si = unit(dir.cross(unit(Vector3::new(u() - 0.5, u() - 0.5, u() - 0.5)))); let o = p + si * h;
  let kind = (u() * 2.0) as usize; let (t, tp) = if kind == 0 { (primitive::sphere(OpKey(3), ti, &id), Rigid::translation(o - Point3::ORIGIN)) } else { let ax = dir.cross(si); let z = Vector3::new(0., 0., 1.); let w = z.cross(ax); let rot = if w.length() < 1e-9 { Rigid::IDENTITY } else { Rigid::rotation(w.normalize().unwrap(), math::atan2(w.length(), z.dot(ax))) }; (primitive::cylinder(OpKey(3), ti, 20.0 * ti, &id), Rigid::translation(o - ax * (10.0 * ti) - Point3::ORIGIN).then_after(&rot)) }; let Ok((t, _)) = t else { println!("CL C{seed} notool"); continue };
  let ts = [Tool { key: ToolKey(1), body: &b, place: bp }, Tool { key: ToolKey(2), body: &t, place: tp }]; let mut line = String::new();
  for (q, op) in [("S", Subtract), ("I", Intersect), ("U", Unite)] { j2::tag(format!("C{seed} {q}")); line += &match if list { j2::jb(OpKey(9), op, &a, &ts) } else { ryukei::boolean::boolean(OpKey(9), op, &a, &ts) } { Ok((x, _)) => format!(" {q}:OK f{} h{:x}", x.faces().count(), format!("{x:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3))), Err(e) => format!(" {q}:{}", format!("{e:?}").replace("InvalidBoolean(", "").split(|c: char| !c.is_alphanumeric()).next().unwrap()) }; }
  println!("CL C{seed} t{tk} b{} k{kind} ti{ti:.2e} d{d:.2e}{line}", b.faces().count()); } }
