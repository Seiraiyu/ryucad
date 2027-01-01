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
fn back(b:&Body)->(usize,f64){let(mut n,mut worst)=(0,0f64);for e in b.edges(){let g=b.edge(e).unwrap();let Some(Curve::Nurbs(c))=b.curve(g.curve)else{continue};
 let f:Vec<_>=b.edge_fins(e).map(|f|b.loop_(b.fin(f).unwrap().loop_).unwrap().face).map(|f|b.surface(b.face(f).unwrap().surface).unwrap()).collect();if f.len()!=2{continue}
 let[t0,t1]=g.interval;let mut ks=vec![t0,t1];let p=c.period().unwrap_or(0.);for k in c.knots().flat(){for q in[-p,0.,p]{if k+q>t0&&k+q<t1{ks.push(k+q)}}}ks.sort_by(f64::total_cmp);ks.dedup();
 let(mut pos,mut neg)=(0.,0.);for w in ks.windows(2){let m=24;for i in 0..m{let t=w[0]+(w[1]-w[0])*(i as f64+0.5)/m as f64;let a=c.eval(t);let nn=|s:&Surface|{let(u,v)=s.project(a.point).param;s.normal(u,v).map(Vector3::from)};
  let(Some(x),Some(y))=(nn(f[0]),nn(f[1]))else{continue};let s=a.d1.length();let al=x.cross(y).dot(a.d1)/s;if al.abs()<1e-6{continue}let l=s*(w[1]-w[0])/m as f64;if al>0.{pos+=l}else{neg+=l}}}
 let m=f64::min(pos,neg);if m>0.{n+=1;worst=worst.max(m)}}(n,worst)}
// Walks from p to the roomiest place reachable by steps shorter than the least distance: no surface is crossed (fix-2284-2285's check).
fn walk(fs:&[Box<dyn Fn(Point3)->f64>],p:Point3)->(Point3,f64){let room=|p:Point3|fs.iter().map(|f|f(p).abs()).fold(f64::INFINITY,f64::min);let mut w=G(Lcg::new(99));let(mut p,mut m)=(p,room(p));
 for _ in 0..600{let mut best=(p,m);for _ in 0..40{let v=w.v(1.);let l=v.length();if l<1e-3{continue}let q=p+v*(0.9*m*w.u(0.2,1.)/l);let r=room(q);if r>best.1{best=(q,r)}}if best.1<=m*(1.+1e-6){break}(p,m)=best;if m>1e-4{break}}(p,m)}
#[test] fn rev2715(){let e=|k:&str,d:u64|std::env::var(k).map_or(d,|x|x.parse().unwrap());let(from,to,step,fam)=(e("FROM",0),e("TO",60),e("STEP",1),e("FAM",99));
 let mut s=from;while s<to{let seed=s;s+=step;let f=(seed%6) as usize;if fam!=99&&fam as usize!=f{continue}
  let mut g=G(Lcg::new(seed*9973+2715));let Some((a,ts))=layout(f,&mut g)else{println!("R {seed} - none");continue};
  if std::env::var("SAY").is_ok(){println!("L {seed} {a:?} {ts:?}")}
  let ts:Vec<T>=match std::env::var("ONE"){Ok(i)=>ts.get(i.parse::<usize>().unwrap()).copied().into_iter().collect(),_=>ts};if ts.is_empty(){continue}
  let ab=a.body(1);let tb:Vec<Body>=ts.iter().enumerate().map(|(i,t)|t.0.body(10+i as u128)).collect();let tools:Vec<Tool>=ts.iter().zip(&tb).enumerate().map(|(i,(t,b))|Tool{key:ToolKey(i as u128+1),body:b,place:t.1}).collect();
  let inv:Vec<Rigid>=ts.iter().map(|t|t.1.inverse()).collect();let fs:Vec<Box<dyn Fn(Point3)->f64>>=std::iter::once(Box::new(move|p|a.d(p)) as Box<dyn Fn(Point3)->f64>).chain(ts.iter().zip(&inv).map(|(t,i)|{let(k,i)=(t.0,*i);Box::new(move|p|k.d(i.apply_point(p))) as Box<dyn Fn(Point3)->f64>})).collect();
  // points: about each tool, about each pair's meeting, about all three's
  let mut pts=vec![];let mut w=G(Lcg::new(seed+77));let small=ts.iter().map(|t|t.0.size()).fold(a.size(),f64::min);
  let mut sets:Vec<Vec<usize>>=(1..fs.len()).map(|i|vec![0,i]).collect();if fs.len()==3{sets.push(vec![0,1,2]);sets.push(vec![0,1,2]);sets.push(vec![1,2])}
  for i in 1..fs.len(){for _ in 0..150{pts.push(ts[i-1].1.apply_point(Point3::ORIGIN+w.v(0.8*ts[i-1].0.size())))}}
  for set in &sets{let fns:Vec<&dyn Fn(Point3)->f64>=set.iter().map(|&i|&*fs[i]).collect();let mut seeds=vec![];for _ in 0..120{let t=ts[set[set.len()-1]-1];let m=match t.0{K::Cyl(r,h)|K::Cone(r,h)|K::Fru(r,_,h)=>Vector3::new(w.u(-r,r),w.u(-r,r),w.u(-h/2.,h/2.)),K::Box(a,b,c)=>Vector3::new(w.u(-a/2.,a/2.),w.u(-b/2.,b/2.),w.u(-c/2.,c/2.)),k=>w.v(k.size())};
    if let Some(p)=onto(&fns,t.1.apply_point(Point3::ORIGIN+m),small){seeds.push(p)}if seeds.len()>=40{break}}if seeds.is_empty(){continue}
   for k in 0..250{let p=seeds[k%seeds.len()];let o=w.l(1e-7,0.3*small);pts.push(p+w.v(o))}}
  if std::env::var("DENSE").is_ok(){for i in 1..fs.len(){let k=ts[i-1].0;if matches!(k,K::Box(..)){continue}for _ in 0..60000{let(q,m,_)=k.at(w.u(0.,6.2832),w.n());let dn=w.l(1e-7,0.1*k.size());pts.push(ts[i-1].1.apply_point(q-m*dn))}}}
  let at:Vec<(Point3,Vec<f64>)>=pts.into_iter().map(|p|(p,fs.iter().map(|f|f(p)).collect::<Vec<f64>>())).filter(|(_,d)|d.iter().all(|d|d.abs()>3e-8)).collect();
  let mut vs=[f64::NAN;3];let va=vol(&ab);
  for(i,(n,op))in[("S",Subtract),("I",Intersect),("U",Unite)].into_iter().enumerate(){let t0=std::time::Instant::now();
   match boolean(OpKey(100),op,&ab,&tools){Err(e)=>{if std::env::var("SAY").is_ok(){println!("E {seed} {n} {e:?}")}println!("R {seed} {n} ref {}",format!("{e:?}").chars().filter(|c|!c.is_whitespace()).take(60).collect::<String>())},
   Ok((x,_))=>{let ms=t0.elapsed().as_millis();let empty=x.faces().next().is_none();let(mut bad,mut asked,mut eg)=(0,0,String::new());
    for(p,d)in&at{let any=d[1..].iter().any(|d|*d<0.);let want=match op{Subtract=>d[0]<0.&&!any,Intersect=>d[0]<0.&&any,_=>d[0]<0.||any};
     let got=if empty{false}else{match point_in_body(&x,*p){Ok(Inclusion::Inside)=>true,Ok(Inclusion::Outside)=>false,_=>continue}};asked+=1;if got!=want{bad+=1;if std::env::var("WALK").is_ok(){let(q,m)=walk(&fs,*p);let ask=|c:Point3,r:f64|{let mut w=G(Lcg::new(5));let(mut ok,mut no,mut un)=(0,0,0);for _ in 0..60{let v=w.v(1.);let v=v*(r*w.n()/v.length().max(1e-3));match point_in_body(&x,c+v){Ok(Inclusion::Inside)=>if want{ok+=1}else{no+=1},Ok(Inclusion::Outside)=>if want{no+=1}else{ok+=1},_=>un+=1}}(ok,no,un)};
 let m0=d.iter().map(|d|d.abs()).fold(f64::INFINITY,f64::min);if bad<=4{for c in [1e-5,1e-6,(m/4.).max(1e-8)]{let mut mp=ryukei::mesh::MeshParams::new(c,0.3);mp.max_triangles=60_000_000;match ryukei::mesh::tessellate(&x,&mp){Ok(ms)=>{let wn=|q:Point3|{let mut s=0.;for t in ms.welded_triangles(){let v=t.map(|i|ms.positions[i as usize]-q);let l=v.map(|v|v.length());let num=v[0].dot(v[1].cross(v[2]));let den=l[0]*l[1]*l[2]+v[0].dot(v[1])*l[2]+v[1].dot(v[2])*l[0]+v[2].dot(v[0])*l[1];s+=2.*num.atan2(den);}s/12.566370614359172};println!("X {seed} {n} want {want} chord {c:.1e} tris {} faults {:?} winding at the point {:.4} walked {:.4}",ms.triangles.len(),ms.faults,wn(*p),wn(q))}Err(e)=>println!("X {seed} {n} chord {c:.1e} {e:?}")}}}
 println!("W {seed} {n} room {m0:.1e} here {:?} walked {:.1e} room {m:.1e} there {:?}",ask(*p,0.9*m0),(q-*p).length(),ask(q,0.9*m));}if eg.is_empty(){eg=format!("{p:?} {d:?}").replace(' ',"")}}}
    vs[i]=vol(&x);let(b,far)=back(&x);let c=if empty{0}else{check::check(&x).len()+check::check_intersections(&x).len()};
    if c>0{println!("F {seed} {n} {:?} || {:?}",check::check(&x),check::check_intersections(&x));}
    println!("R {seed} {n} ok f{} h{:016x} bad{bad}/{asked} back{b}:{far:.1e} check{c} v{:e} {ms}ms {eg}",x.faces().count(),format!("{x:?}").bytes().fold(0xcbf29ce484222325u64,|h,x|(h^x as u64).wrapping_mul(0x100000001b3)),vs[i]);}}}
  let vt=if tb.len()==1{vol(&tb[0])}else{f64::NAN};println!("V {seed} {va:e} {vt:e} SI {:e} UI {:e}",vs[0]+vs[1]-va,vs[2]+vs[1]-va-vt);
 }println!("END {from}")}
