#![allow(warnings)]
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::measure::*; use ryukei::name::OpKey; use ryukei::primitive; use ryukei::topo::Body; use ryustep::*;
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } mass(b, 1.0, &MassOptions { chord: Some(1e-2), ..MassOptions::default() }).map_or(f64::NAN, |x| x.volume.value()) }
fn dir(k: usize) -> Vector3 { let v = [Vector3::new(1.0, 2.0, -1.0), Vector3::new(-2.0, 1.0, 1.0), Vector3::new(1.0, -1.0, 2.0), Vector3::new(2.0, 1.0, 1.0), Vector3::new(-1.0, -2.0, 1.0)][k % 5]; v * (1.0 / v.length()) }
#[test] fn export() { const S: f64 = 0.01; for by in [1e-6, 1e-5, 3e-5] {
 let b = primitive::block(OpKey(1), S, S, S, &Rigid::IDENTITY).unwrap().0; let b = ryukei_testkit::tolerant_bytes::tolerant_with(OpKey(9), &b, by, dir, |v| dir(v + 2)).unwrap();
 let o = WriteOptions { unit: LengthUnit::Millimeter, file_name: "tilt".into(), time_stamp: "2026-12-30T00:00:00".into(), ..WriteOptions::default() };
 let bytes = match write(&WriteModel { products: vec![Product { id: "box".into(), name: "box".into(), bodies: vec![b.clone()], children: vec![], ..Default::default() }] }, &o) { Ok(x) => x, Err(e) => { println!("EXP {by:e} write {e:?}"); continue } };
 let f = format!("/tmp/s2344/tilt/box-{}um.step", (by * 1e6).round()); std::fs::write(&f, &bytes).unwrap();
 let m = read(&bytes, &ReadOptions { key: OpKey(5), heal: Default::default() }).unwrap();
 for r in &m.bodies { let c = match &r.result { Ok(x) => &x.0, Err(e) => { println!("EXP {f} read {e:?}"); continue } }; let t = |b: &Body| b.edges().map(|e| b.edge(e).unwrap().tolerance.get()).fold(0.0, f64::max);
  println!("EXP {f} edges {} worst tol {:e} was {:e} vol {:.6e}", c.edges().count(), t(c), t(&b), vol(c));
  for deg in [3.0f64, 4.0, 5.0, 5.5] { let along = Rigid::rotation(UnitVector3::Y, core::f64::consts::FRAC_PI_2); let tilt = Rigid::rotation(UnitVector3::Z, deg * core::f64::consts::PI / 180.0); let place = Rigid::translation(Vector3::new(-S, 0.1 * S, S)).then_after(&tilt.then_after(&along)); let rod = primitive::cylinder(OpKey(2), S / 5.0, 3.0 * S, &place).unwrap().0;
   for (n, op) in [("S", Subtract), ("I", Intersect), ("U", Unite)] { println!("EXP   {deg} {n} {}", match boolean(OpKey(41), op, c, &[Tool { key: ToolKey(1), body: &rod, place: Rigid::IDENTITY }]) { Ok((x, _)) => format!("faces {} vol {:.6e}", x.faces().count(), vol(&x)), Err(e) => format!("{e:?}").chars().take(40).collect() }); } } } } }
