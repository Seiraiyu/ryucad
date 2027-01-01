//! Scratch (#2353): a countersink and a plain hole of the same circle in each flat face the booleans' wider rule flags: a cone's cut is looked at by that rule, a cylinder's isn't.
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::name::OpKey; use ryukei::primitive; use ryustep::{ReadOptions, read};
use ryukei::intersect::{Inclusion, point_in_body};
fn main() { for f in std::env::args().skip(1) { let model = read(&std::fs::read(&f).unwrap(), &ReadOptions { key: OpKey(7), heal: Default::default() }).unwrap();
 for b in model.bodies { let Ok((body, _, _)) = b.result else { continue }; let want = std::env::var("FACE").unwrap(); let faces: Vec<_> = body.faces().filter(|f| format!("{f:?}") == want).map(|f| (f, 0)).collect(); let all = faces.len(); println!("base faces {} checks {}", body.faces().count(), ryukei::check::check(&body).len());
  println!("FILE {} #{} flagged faces {all}", f.rsplit('/').next().unwrap(), b.representation);
  for (face, _) in faces { let fc = body.face(face).unwrap(); let Some(Surface::Plane(pl)) = body.surface(fc.surface) else { continue }; let fr = pl.frame();
   let mut pts = vec![]; for l in body.face_loops(face) { for fi in body.loop_fins(l) { let e = body.edge(body.fin(fi).unwrap().edge).unwrap(); let c = body.curve(e.curve).unwrap(); for k in 0..9 { pts.push(fr.to_local(c.point(e.interval[0] + (e.interval[1] - e.interval[0]) * k as f64 / 8.0))); } } }
   let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)); for p in &pts { lo = (lo.0.min(p.x), lo.1.min(p.y)); hi = (hi.0.max(p.x), hi.1.max(p.y)); }
   let size = (hi.0 - lo.0).min(hi.1 - lo.1); let mut done = 0; let mut tried = vec![];
   for k in 0..400u32 { if done >= 3 { break; } let h = |b: u32| { let (mut i, mut f, mut r) = (k + 1, 1.0, 0.0); while i > 0 { f /= b as f64; r += f * (i % b) as f64; i /= b; } r }; let (x, y) = (lo.0 + (hi.0 - lo.0) * h(2), lo.1 + (hi.1 - lo.1) * h(3));
    let p = fr.to_world(x, y, 0.0); let n = fr.z().get(); let r = (0.02 * size).max(2e-5); let ins = |q: Point3| matches!(point_in_body(&body, q), Ok(Inclusion::Inside)); let (up, dn) = (ins(p + n * (0.1 * r)), ins(p - n * (0.1 * r))); if up == dn { continue; }
    // the hole stays on the face: its rim is as far again from every side
    let w = if up { n } else { -n }; if (0..8).any(|i| { let t = i as f64 * 0.785; let q = fr.to_world(x + 2.0 * r * ryukei::math::cos(t), y + 2.0 * r * ryukei::math::sin(t), 0.0); !ins(q + w * (0.1 * r)) || ins(q - w * (0.1 * r)) }) { continue; }
    done += 1; let rot = { let z = Vector3::new(0., 0., 1.); let c = z.cross(w); if c.length() < 1e-9 { if w.z > 0.0 { Rigid::IDENTITY } else { Rigid::rotation(UnitVector3::X, core::f64::consts::PI) } } else { Rigid::rotation(c.normalize().unwrap(), ryukei::math::atan2(c.length(), w.z)) } };
    let at = Rigid::translation(p - w * (0.5 * r) - Point3::ORIGIN).then_after(&rot); let cone = primitive::cone(OpKey(1), 1.5 * r, 1.5 * r, &Rigid::IDENTITY).unwrap().0; let cyl = primitive::cylinder(OpKey(1), r, 1.5 * r, &Rigid::IDENTITY).unwrap().0;
    let go = |t| match boolean(OpKey(9), BooleanOp::Subtract, &body, &[Tool { key: ToolKey(1), body: t, place: at }]) { Ok((x, _)) => { let v = |b: &ryukei::topo::Body| ryukei::measure::mass(b, 1.0, &Default::default()).map_or(f64::NAN, |m| m.volume.value()); format!("built {} faces, lost {:.4e} m3, cone part {:.4e}, check {}", x.faces().count(), v(&body) - v(&x), core::f64::consts::PI * r * r * r / 3.0, ryukei::check::check(&x).len()) }, Err(e) => format!("REFUSED {e:?}").chars().take(110).collect() };
    tried.push(format!("cone {} | cylinder {}", go(&cone), go(&cyl))); }
   println!(" {face:?} size {size:.2e} holes {done}"); for t in tried { println!("    {t}"); } } } } }
