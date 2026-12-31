#![allow(warnings)]
use ryukei::boolean::*; use ryukei::codec::*; use ryukei::geom::*; use ryukei::mesh::*; use ryukei::name::OpKey; use ryukei::{check, primitive};
#[test] fn enc() { let f = "/tmp/s2344/body9502.bin";
 if std::env::var("MAKE").is_ok() { let (r,h) = (0.003922999186219812, 0.0016059334296865244); let t = |x,y,z| Rigid::translation(Vector3::new(x,y,z));
  let x = Vector3::new(0.593778953815999, -0.8046282085567084, 0.0); let y = Vector3::new(0.6996158093309081, 0.5162845882358378, 0.49395135720474537);
  let p = Rigid::from_frame(&Frame::new(Point3::new(0.005249141589004425, 0.0038736107690707363, -0.011483422851075925), x.cross(y), x).unwrap());
  let c = primitive::cone(OpKey(1), r, h, &t(0.0,0.0,-h)).unwrap().0; let b = primitive::block(OpKey(2), 0.1888812367443461, 0.00013782161138261234, 0.03349938359576623, &Rigid::IDENTITY).unwrap().0;
  match boolean(OpKey(9), BooleanOp::Unite, &c, &[Tool{key:ToolKey(1),body:&b,place:p}]) { Ok(x) => std::fs::write(f, encode_body(&x.0)).unwrap(), Err(e) => println!("REFUSED {e:?}") } }
 let x = decode_body(&std::fs::read(f).unwrap()).unwrap(); println!("bytes {} check {:?} intersections {:?}", std::fs::metadata(f).unwrap().len(), check::check(&x), check::check_intersections(&x));
 for c in [1e-6,2e-6,5e-6,1e-5,5e-5,2e-4] { println!("chord {c:e} {:?}", tessellate(&x, &MeshParams::new(c, 0.5)).map(|m| m.faults)); }
 println!("{:?}", ryukei::measure::mass(&x, 1.0, &Default::default()).map(|m| m.volume));
 let f = x.faces().next().unwrap(); let s = x.surface(x.face(f).unwrap().surface).unwrap(); println!("{s:?} domain {:?}", s.domain());
 for l in x.face_loops(f) { println!("loop"); for q in x.loop_fins(l) { let fin = x.fin(q).unwrap(); let e = x.edge(fin.edge).unwrap(); let c = x.curve(e.curve).unwrap(); let n = 8; print!("E{} {:?} tol {:.1e}", fin.edge.index(), fin.sense, e.tolerance.get()); for i in 0..=n { let t = e.interval[0]+(e.interval[1]-e.interval[0])*i as f64/n as f64; let k = s.project(c.point(t)); print!(" ({:.4},{:.6e})", k.param.0, k.param.1); } println!(); } } }
