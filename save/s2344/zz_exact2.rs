#![allow(warnings)]
use ryukei_testkit::Lcg; use ryukei::geom::*;
// exact-ish depth and volume of the common part, for chosen seeds
#[test] fn exact() { let ten = |x: f64| ryukei::math::exp(x * core::f64::consts::LN_10); let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
 let part: usize = std::env::var("PART").unwrap().parse().unwrap(); for seed in std::fs::read_to_string("/tmp/s2344/seeds").unwrap().split_whitespace().map(|x| x.parse::<u64>().unwrap()).skip(part).step_by(3) { let mut g = Lcg::new(seed * 6151 + 11); let mut u = || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
  let r = ten(-3.0 + 2.0*u()); let hh = r * ten(-1.5 + 3.5*u()); let w = ten(-7.3 + 2.8*u()); let s = [w*ten(u()-0.5), w*ten(u()-0.5), w*(1.0+u())*ten(1.5*u()*u())];
  let under = s[2]*(0.05+0.9*u()); let half = ryukei::math::atan2(r, hh);
  let turn = if u()<0.4 {0.0} else {6.28*u()}; let lean = if u()<0.5 {0.0} else {half*(2.4*u()-1.2)}; let (dx,dy) = if u()<0.4 {(0.0,0.0)} else {(-s[0]*u(), if u()<0.5 {0.0} else {-s[1]*u()})};
  let p = t(dx,dy,0.0).then_after(&Rigid::rotation(UnitVector3::Z, turn)).then_after(&Rigid::rotation(UnitVector3::X, lean)).then_after(&t(0.0,0.0,-under));
  let m = 60usize; let (mut hit, mut deep) = (0u64, 0.0f64); let slant = (1.0+(hh/r)*(hh/r)).sqrt(); let mut bb = [[f64::MAX, f64::MIN];3];
  for i in 0..m { for j in 0..m { for k in 0..m { let f = |i: usize, l: f64| l*(i as f64+0.5)/m as f64; let q = [f(i,s[0]),f(j,s[1]),f(k,s[2])]; let w = p.apply_point(Point3::new(q[0],q[1],q[2])); let c = (-w.z - (w.x*w.x+w.y*w.y).sqrt()*hh/r)/slant; if c > 0.0 && w.z > -hh { hit += 1; let e = (0..3).map(|a| q[a].min(s[a]-q[a])).fold(c, f64::min); deep = deep.max(e); for a in 0..3 { bb[a][0] = bb[a][0].min(q[a]); bb[a][1] = bb[a][1].max(q[a]); } } } } }
  println!("EX T{seed} box {s:?} r{r:?} h{hh:?} turn {turn:?} lean {lean:?} dx {dx:?} dy {dy:?} under {under:?} hits {hit} common/box {:.4e} deepest point {deep:.2e} spans {:?}", hit as f64/(m*m*m) as f64, bb.map(|x| x[1]-x[0])); } }
