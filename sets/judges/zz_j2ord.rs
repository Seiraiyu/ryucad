#![allow(warnings)]
#[path = "j2/mod.rs"] mod j2;
use ryukei::blend::{BlendKind, EdgeBlend, blend}; use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean}; use ryukei::geom::*; use ryukei::name::OpKey; use ryukei::primitive; use ryukei::topo::Body; use ryustep::{ReadOptions, read};
fn h(b: &Body) -> u64 { format!("{b:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3)) }
fn show(r: Result<Body, String>) -> String { match r { Ok(b) => format!("{} {:016x}", b.faces().count(), h(&b)), Err(e) => format!("E {}", e.chars().take(60).collect::<String>().replace(' ', "_")) } }
#[test] fn ord() { let file = std::env::var("FILE").unwrap(); let n: usize = std::env::var("N").map_or(12, |x| x.parse().unwrap()); let short = file.rsplit('/').next().unwrap().to_string();
 let m = read(&std::fs::read(&file).unwrap(), &ReadOptions { key: OpKey(5), heal: Default::default() }).unwrap();
 let mut bodies: Vec<Body> = m.bodies.iter().filter_map(|b| b.result.as_ref().ok().map(|x| x.0.clone())).take(6).collect();
 for (bi, b) in bodies.iter().enumerate() { if b.kind() != ryukei::topo::BodyKind::Solid { continue; }
  let Some(bx) = b.faces().map(|f| ryukei::intersect::face_box(b, f)).reduce(|x, y| x.union(&y)) else { continue }; let size = (bx.max() - bx.min()).length(); let mid = bx.min() + (bx.max() - bx.min()) * 0.5;
  let edges: Vec<_> = b.edges().collect(); let step = (edges.len() / n).max(1);
  let run = |what: String, tool: &Body, place: Rigid| { for (o, op) in [("S", Subtract), ("I", Intersect), ("U", Unite)] { let t = std::time::Instant::now(); j2::tag(format!("ORD {short} b{bi} {what} {o}")); let r = j2::jb(OpKey(9), op, b, &[Tool { key: ToolKey(1), body: tool, place }]); let ms = t.elapsed().as_secs_f64() * 1e3; println!("ORD {short} b{bi} {what} {o} = {} ms {ms:.2}", show(r.map(|x| x.0).map_err(|e| format!("{e:?}")))); } };
  let rod = primitive::cylinder(OpKey(40), size / 40.0, 2.0 * size, &Rigid::IDENTITY).unwrap().0; let bl = primitive::block(OpKey(41), size / 15.0, size / 20.0, size / 12.0, &Rigid::IDENTITY).unwrap().0; let sp = primitive::sphere(OpKey(42), size / 25.0, &Rigid::IDENTITY).unwrap().0; let to = primitive::torus(OpKey(43), size / 20.0, size / 60.0, &Rigid::IDENTITY).unwrap().0; let co = primitive::cone(OpKey(44), size / 20.0, size / 10.0, &Rigid::IDENTITY).unwrap().0;
  run("rod mid".into(), &rod, Rigid::translation(Vector3::new(mid.x, mid.y, bx.min().z - size / 2.0)));
  for (i, &e) in edges.iter().step_by(step).take(n).enumerate() { let x = b.edge(e).unwrap(); let c = b.curve(x.curve).unwrap(); let q = c.point((x.interval[0] + x.interval[1]) * 0.5); let v = c.point(x.interval[0]); let at = |p: Point3, dz: f64| Rigid::translation(Vector3::new(p.x, p.y, p.z + dz));
   match i % 5 { 0 => run(format!("e{i} rod"), &rod, at(q, -size)), 1 => run(format!("e{i} box"), &bl, at(v, 0.0)), 2 => run(format!("e{i} sphere"), &sp, at(q, 0.0)), 3 => run(format!("e{i} torus"), &to, at(v, 0.0)), _ => run(format!("e{i} cone"), &co, at(q, 0.0)) }
   if let Ok(chain) = ryukei::blend::tangent_chain(b, e) { let bs: Vec<EdgeBlend> = chain.iter().map(|&e| EdgeBlend { edge: b.edge(e).unwrap().name, kind: BlendKind::Fillet { radius: size / 300.0 } }).collect(); let t = std::time::Instant::now(); let r = blend(OpKey(45), b, &bs); let ms = t.elapsed().as_secs_f64() * 1e3; println!("ORD {short} b{bi} e{i} fillet = {} ms {ms:.2}", show(r.map(|x| x.0).map_err(|e| format!("{e:?}")))); } }
 } println!("ORDEND {short} {}", m.bodies.len()); }
