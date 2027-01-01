#![allow(warnings)]
// Review probe of #2715/#2764, not for merging: seeded layouts judged by formulas, aimed points, edge direction and volumes.
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey, boolean};
use ryukei::geom::*; use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::measure::{MassOptions, mass}; use ryukei::name::OpKey;
use ryukei::{primitive, topo::Body, check}; use ryukei_testkit::Lcg;
struct G(Lcg);
impl G { fn n(&mut self)->f64{(self.0.next_u64()>>11) as f64/(1u64<<53) as f64} fn u(&mut self,a:f64,b:f64)->f64{a+(b-a)*self.n()}
 fn l(&mut self,a:f64,b:f64)->f64{(self.u(a.ln(),b.ln())).exp()} fn k(&mut self,n:usize)->usize{((self.n()*n as f64) as usize).min(n-1)}
 fn v(&mut self,s:f64)->Vector3{Vector3::new(self.u(-s,s),self.u(-s,s),self.u(-s,s))} }
#[derive(Clone,Copy,Debug)] enum K{Sph(f64),Cyl(f64,f64),Cone(f64,f64),Fru(f64,f64,f64),Tor(f64,f64),Box(f64,f64,f64)}
// All centred on the origin but for the cone's and frustum's, which stand on z = -h/2.
impl K { fn d(self,p:Point3)->f64{let q=p.x.hypot(p.y);match self{K::Sph(r)=>q.hypot(p.z)-r,K::Tor(a,b)=>(q-a).hypot(p.z)-b,K::Cyl(r,h)=>(q-r).max(p.z.abs()-h/2.),
  K::Cone(r,h)=>K::Fru(r,0.,h).d(p),K::Fru(a,b,h)=>{let z=p.z+h/2.;let l=(a-b).hypot(h);(((q-a)*h+z*(a-b))/l).max(p.z.abs()-h/2.)}
  K::Box(a,b,c)=>(p.x.abs()-a/2.).max(p.y.abs()-b/2.).max(p.z.abs()-c/2.)}}
 fn body(self,k:u128)->Body{let m=|h:f64|Rigid::translation(Vector3::new(0.,0.,-h/2.));let k=OpKey(k);match self{K::Sph(r)=>primitive::sphere(k,r,&Rigid::IDENTITY),K::Tor(a,b)=>primitive::torus(k,a,b,&Rigid::IDENTITY),
  K::Cyl(r,h)=>primitive::cylinder(k,r,h,&m(h)),K::Cone(r,h)=>primitive::cone(k,r,h,&m(h)),K::Fru(a,b,h)=>primitive::frustum(k,a,b,h,&m(h)),K::Box(a,b,c)=>primitive::block(k,a,b,c,&Rigid::translation(Vector3::new(-a/2.,-b/2.,-c/2.)))}.unwrap().0}
 fn size(self)->f64{match self{K::Sph(r)=>r,K::Tor(a,b)=>a+b,K::Cyl(r,h)=>r.hypot(h/2.),K::Cone(r,h)=>r.hypot(h/2.),K::Fru(a,b,h)=>a.max(b).hypot(h/2.),K::Box(a,b,c)=>a.hypot(b).hypot(c)/2.}}
 // a point of the curved side, its normal, a tangent
 fn at(self,t:f64,u:f64)->(Point3,Vector3,Vector3){let(s,c)=t.sin_cos();let ring=Vector3::new(-s,c,0.);let o=|a,b,c|Point3::new(a,b,c);match self{
  K::Sph(r)=>{let z=2.*u-1.;let q=(1.-z*z).sqrt();(o(q*c*r,q*s*r,z*r),Vector3::new(q*c,q*s,z),ring)}
  K::Tor(a,b)=>{let(v,w)=(6.283*u).sin_cos();let q=a+b*w;(o(q*c,q*s,b*v),Vector3::new(w*c,w*s,v),ring)}
  K::Cyl(r,h)=>(o(r*c,r*s,(u-0.5)*h),Vector3::new(c,s,0.),ring),K::Cone(r,h)=>K::Fru(r,0.,h).at(t,u),
  K::Fru(a,b,h)=>{let l=(a-b).hypot(h);let q=a+(b-a)*u;(o(q*c,q*s,(u-0.5)*h),Vector3::new(c*h/l,s*h/l,(a-b)/l),ring)}
  K::Box(..)=>unreachable!()}} }
fn frame(o:Point3,z:Vector3,x:Vector3)->Option<Rigid>{Frame::new(o,z,x).ok().map(|f|Rigid::from_frame(&f))}
type T=(K,Rigid);
fn target(g:&mut G)->K{let r=g.l(0.003,0.1);let h=r*g.u(0.8,3.);match g.k(6){0=>K::Sph(r),1|2=>K::Cyl(r,h),3=>K::Cone(r,h),4=>K::Fru(r,r*g.u(0.2,0.9),h),_=>K::Tor(r,r*g.u(0.15,0.5))}}
fn lean(g:&mut G,a:K,p:Point3,n:Vector3,t:Vector3,steep:[f64;2])->Option<T>{let b=n.cross(t);let th=g.u(0.,6.2832);let dir=t*th.cos()+b*th.sin();let e=g.l(steep[0],steep[1]).to_radians();
 let z=(dir*e.cos()+n*e.sin())*if g.k(2)==0{1.}else{-1.};let s=a.size();let r=s*g.l(1e-3,0.15);let h=s*g.u(0.8,4.);
 let k=match g.k(5){0|1|2=>K::Cyl(r,h),3=>K::Cone(r,h),_=>K::Fru(r,r*g.u(0.2,0.95),h)};let x=g.v(1.);let along=g.u(-0.3,0.3)*h;frame(p+z*along,z,x).map(|f|(k,f))}
fn layout(fam:usize,g:&mut G)->Option<(K,Vec<T>)>{let a=target(g);let(p,n,t)=a.at(g.u(0.,6.2832),g.u(0.05,0.95));let b=n.cross(t);Some(match fam{
 // a thin tool leaning through
 0=>(a,vec![lean(g,a,p,n,t,[0.2,60.])?]),
 // two whose mouths run into each other
 1=>{let one=lean(g,a,p,n,t,[1.,80.])?;let r=match one.0{K::Cyl(r,_)|K::Cone(r,_)=>r,K::Fru(r,..)=>r,_=>0.};let q=p+(t*g.u(-1.5,1.5)+b*g.u(-1.5,1.5))*r;(a,vec![one,lean(g,a,q,n,t,[1.,80.])?])}
 // a box's edge nanometres off the wall, and one more at the cut
 2=>{let w=[0,1,2].map(|_|a.size()*g.l(0.03,0.6));let th=[0.,1.5708,g.u(0.,3.14)][g.k(3)];let along=t*th.cos()+b*th.sin();let side=n.cross(along);let f=g.u(1.7,4.5);let x=n*f.cos()+side*f.sin();
  let y=along.cross(x);let off=g.l(1e-9,3e-7)*if g.k(4)==0{-1.}else{1.};let c=p+n*off+x*(w[0]/2.)+y*(w[1]/2.)+along*(w[2]*g.u(-0.5,0.5));let bx=(K::Box(w[0],w[1],w[2]),frame(c,along,x)?);
  let q=p+along*(w[2]*g.u(-0.6,0.6));let s=a.size()*g.l(0.01,0.3);let more=match g.k(3){0=>None,1=>{let z=g.v(1.);let x=g.v(1.);Some((K::Sph(s),frame(q+g.v(0.7*s),z,x)?))}_=>lean(g,a,q,n,t,[1.,80.])};(a,[Some(bx),more].into_iter().flatten().collect())}
 // a rod nearly touching, along or askew
 3=>{let r=a.size()*g.l(0.02,0.8);let h=a.size()*g.u(1.,4.);let gap=[0.,g.l(1e-10,1e-5),-g.l(1e-10,1e-5),-g.l(1e-5,1e-2)*r][g.k(4)];let th=g.u(0.,6.2832);let ti=[0.,g.l(1e-7,0.1),g.u(-0.3,0.3)][g.k(3)];let z=t*th.cos()+b*th.sin()+n*ti;
  let k=if g.k(3)==0{K::Fru(r,r*g.u(0.9,1.1),h)}else{K::Cyl(r,h)};(a,vec![(k,frame(p+n*(r+gap),z,n)?)])}
 // two curved tools and the target, ordinary sizes, a common point forced near the wall
 4=>{let mut v=vec![];for _ in 0..2{let s=a.size();let r=s*g.u(0.1,0.7);let h=r*g.u(0.8,4.);let k=match g.k(5){0=>K::Sph(r),1|2=>K::Cyl(r,h),3=>K::Cone(r,h),_=>K::Tor(r,r*0.25)};let(q,m,_)=k.at(g.u(0.,6.28),g.u(0.1,0.9));
   let turn=frame(Point3::ORIGIN,g.v(1.),g.v(1.))?;let q=turn.apply_point(q);let j=if g.k(2)==0{0.}else{g.l(1e-9,0.1)*s};let to=p+g.v(1.)*j;v.push((k,turn.then_after(&Rigid::translation(to-q))))}(a,v)}
 // a wide shallow tool along the wall's own line: cylinder on cylinder, cone on cone, nearly parallel axes
 _=>{let s=a.size();let r=s*g.l(0.05,1.5);let h=s*g.u(0.5,4.);let th=[0.,1.5708,g.u(0.,6.28)][g.k(3)];let dir=t*th.cos()+b*th.sin();let e=g.l(1e-5,0.1);let z=dir*e.cos()+n*e.sin();let deep=g.l(1e-7,0.3)*r;
  (a,vec![(K::Cyl(r,h),frame(p+n*(r-deep),z,n)?)])}})}
// Newton of least length onto all the given surfaces
fn onto(fs:&[&dyn Fn(Point3)->f64],mut p:Point3,small:f64)->Option<Point3>{for _ in 0..30{let d:Vec<f64>=fs.iter().map(|f|f(p)).collect();if d.iter().all(|d|d.abs()<1e-9){return Some(p)}let h=1e-5*small;
 let gr:Vec<Vector3>=fs.iter().map(|f|{let c=|v:Vector3|(f(p+v)-f(p-v))*0.5/h;Vector3::new(c(Vector3::new(h,0.,0.)),c(Vector3::new(0.,h,0.)),c(Vector3::new(0.,0.,h)))}).collect();let n=fs.len();
 let mut m:Vec<Vec<f64>>=(0..n).map(|i|(0..n).map(|j|gr[i].dot(gr[j])+if i==j{1e-9}else{0.}).chain([d[i]]).collect()).collect();
 for i in 0..n{for j in 0..n{if i!=j{let f=m[j][i]/m[i][i];for k in i..=n{m[j][k]-=f*m[i][k]}}}}let st=(0..n).fold(Vector3::ZERO,|s,i|s+gr[i]*(m[i][n]/m[i][i]));let l=st.length();if !l.is_finite(){return None}p=p-st*(0.3*small/l.max(0.3*small));}None}
fn vol(b:&Body)->f64{if b.faces().next().is_none(){return 0.}mass(b,1.,&MassOptions{chord:Some(1e-2),..Default::default()}).map_or(f64::NAN,|m|m.volume.value())}
// edges that run back along themselves, and the longest backward stretch

use ryukei::boolean::BooleanOp;
fn put(op:BooleanOp,a:bool,b:bool)->bool{match op{Subtract=>a&&!b,Intersect=>a&&b,_=>a||b}}
fn hash(b:&Body)->u64{format!("{b:?}").bytes().fold(0xcbf29ce484222325u64,|h,c|(h^c as u64).wrapping_mul(0x100000001b3))}
fn said(r:&Option<Body>)->String{match r{None=>"refused".into(),Some(b)=>format!("v {} h {:016x}",b.faces().count(),hash(b))}}
// each layout's results, each asked about 600 points and cut again MORE times: one line a result, no switch, so any kernel builds it
#[test] fn two(){let e=|k:&str,d:u64|std::env::var(k).map_or(d,|x|x.parse().unwrap());let(from,to,step,more)=(e("FROM",0),e("TO",60),e("STEP",1),e("MORE",4) as usize);
 let mut s=from;while s<to{let seed=s;s+=step;let mut g=G(Lcg::new(seed*9973+2715));let Some((a,ts))=layout((seed%6) as usize,&mut g)else{continue};if ts.is_empty(){continue}
  let ab=a.body(1);let tb:Vec<Body>=ts.iter().enumerate().map(|(i,t)|t.0.body(10+i as u128)).collect();let tools:Vec<Tool>=ts.iter().zip(&tb).enumerate().map(|(i,(t,b))|Tool{key:ToolKey(i as u128+1),body:b,place:t.1}).collect();let inv:Vec<Rigid>=ts.iter().map(|t|t.1.inverse()).collect();let(at,size,far)=(ts[0].1,ts[0].0.size(),a.size());
  for(nm,op)in[("S",Subtract),("I",Intersect),("U",Unite)]{let x=boolean(OpKey(100),op,&ab,&tools).ok().map(|x|x.0);println!("W1 {seed}{nm} | {}",said(&x));let Some(x)=x else{continue};if x.faces().next().is_none(){continue}
   let mut w=G(Lcg::new(seed*31+7));let(mut asked,mut off,mut unsure)=(0,0,0);for i in 0..600{let p=at.apply_point(Point3::ORIGIN+w.v([0.8,0.05,0.005,1.2][i%4]*size));let ds:Vec<f64>=ts.iter().zip(&inv).map(|(t,i)|t.0.d(i.apply_point(p))).collect();let d0=a.d(p);if ds.iter().fold(d0.abs(),|m,d|m.min(d.abs()))<1e-7{continue}
    asked+=1;let want=put(op,d0<0.,ds.iter().any(|d|*d<0.));match point_in_body(&x,p){Err(_)=>unsure+=1,Ok(Inclusion::Boundary)=>{}Ok(y)=>if (y==Inclusion::Inside)!=want{off+=1}}}
   println!("WP {seed}{nm} | asked {asked} misread {off} unsure {unsure}");
   for i in 0..more{let r=size*w.l(0.05,0.9);let k=match w.k(4){0|1=>K::Cyl(r*0.4,4.*far),2=>K::Sph(r),_=>K::Box(r,r*w.u(0.3,2.),r*w.u(0.3,2.))};let c=at.apply_point(Point3::ORIGIN+w.v(0.8*size));let(z,xx)=(w.v(1.),w.v(1.));let Some(pl)=frame(c,z,xx)else{continue};let op2=[Subtract,Unite,Intersect][w.k(3)];
    let y=boolean(OpKey(200),op2,&x,&[Tool{key:ToolKey(9),body:&k.body(50),place:pl}]).ok().map(|x|x.0);println!("W2 {seed}{nm}{i} | {}",said(&y));}}}}
