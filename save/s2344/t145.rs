use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::measure::*; use ryukei::name::OpKey; use ryukei::{check, primitive};
#[test] fn t145() { let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z)); let (r, h) = (0.009668185153680169, 0.6367980023483614); let s = [4.1536729879751285e-7, 4.110861042028834e-7, 2.535828370205679e-6];
 let p = t(-2.6995398984014668e-8, 0.0, 0.0).then_after(&Rigid::rotation(UnitVector3::Z, 1.7926282358558858)).then_after(&t(0.0, 0.0, -2.3505631535011966e-6));
 let c = primitive::cone(OpKey(1), r, h, &t(0.0, 0.0, -h)).unwrap().0; let b = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::IDENTITY).unwrap().0;
 let v = |x: &ryukei::topo::Body| if x.faces().next().is_none() { 0.0 } else { mass(x, 1.0, &MassOptions { chord: Some(1e-2), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value()) };
 println!("T145 cone {:.17e} box {:.17e} (sizes {:.17e})", v(&c), v(&b), s[0]*s[1]*s[2]);
 for (n, a, k, q) in [("cone", &c, &b, p), ("box", &b, &c, p.inverse())] { for op in [Subtract, Intersect, Unite] { match boolean(OpKey(9), op, a, &[Tool { key: ToolKey(1), body: k, place: q }]) {
  Ok((x, _)) => println!("T145 {n} {op:?} faces {} shells {} vol {:.17e} check {:?}{:?}", x.faces().count(), x.shells().count(), v(&x), check::check(&x), check::check_intersections(&x)), Err(e) => println!("T145 {n} {op:?} {e:?}") } } } }
