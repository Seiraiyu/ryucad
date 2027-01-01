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

type F=Box<dyn Fn(Point3)->f64>;
use ryukei::intersect::{PINCH,FLIPS,crossed}; use std::sync::atomic::Ordering::SeqCst; use ryukei::boolean::BooleanOp;
fn trip(b:&Body)->Option<Body>{use ryustep::*;let w=write(&WriteModel{products:vec![Product{id:"p".into(),name:"p".into(),bodies:vec![b.clone()],children:vec![],..Default::default()}]},&WriteOptions{unit:LengthUnit::Meter,..Default::default()}).ok()?;let m=read(&w,&ReadOptions{key:OpKey(5),heal:Default::default()}).ok()?;(m.bodies.len()==1).then(||m.bodies[0].result.clone().ok().map(|x|x.0)).flatten()}
fn put(op:BooleanOp,a:bool,b:bool)->bool{match op{Subtract=>a&&!b,Intersect=>a&&b,_=>a||b}}
fn ask(x:&Body,p:Point3,on:bool)->Option<Inclusion>{PINCH.store(on,SeqCst);let r=point_in_body(x,p).ok();PINCH.store(false,SeqCst);r}
// both ways: body, and how many decisions the cancelling changed
fn both(op:BooleanOp,x:&Body,b:&Body,pl:Rigid)->([Option<Body>;2],usize){let mut fl=0;let r=[false,true].map(|on|{PINCH.store(on,SeqCst);FLIPS.store(0,SeqCst);let r=boolean(OpKey(200),op,x,&[Tool{key:ToolKey(9),body:b,place:pl}]).ok().map(|x|x.0);fl=FLIPS.load(SeqCst);PINCH.store(false,SeqCst);r});(r,fl)}
// a body against its truth at points about a place: wrong points, twice asked about 1 nm off so one misread can't count
fn wrong(y:&Body,truth:&dyn Fn(Point3)->(bool,f64),pts:&[Point3])->usize{let empty=y.faces().next().is_none();let mut w=G(Lcg::new(3));pts.iter().filter(|p|{let(want,room)=truth(**p);room>3e-8&&!empty_ok(y,empty,**p,want)&&(0..20).filter(|_|{let q=**p+w.v(0.5*room.min(1e-6));!empty_ok(y,empty,q,want)}).count()>=11}).count()}
fn empty_ok(y:&Body,empty:bool,p:Point3,want:bool)->bool{if empty{return !want}match ask(y,p,true){Some(Inclusion::Inside)=>want,Some(Inclusion::Outside)=>!want,_=>true}}
fn trace(x:&Body,p:Point3,truth:&dyn Fn(Point3)->(bool,f64)){use ryukei::intersect::*;PINCH.store(true,SeqCst);for dr in [[0.8432,0.3721,0.3879],[-0.2914,0.9137,0.2833],[0.1871,-0.4187,0.8886]]{let dir=Vector3::new(dr[0],dr[1],dr[2]).normalize().unwrap().get();let line=Curve::Line(Line::new(p,dir).unwrap());println!("   ray");
 for f in x.faces(){let su=x.surface(x.face(f).unwrap().surface).unwrap();if let Ok(hs)=curve_surface(&line,[0.,3.],su,1e-8){for hh in hs{if let CurveHit::Point{t,point,before,after}=hh{let pr=su.project(point).param;let pl=point_in_face(x,f,Point2::new(pr.0,pr.1));let nn=Vector3::from(su.normal(pr.0,pr.1).unwrap());let tr=[1e-9,1e-8,1e-7].map(|h|truth(point-nn*h).0!=truth(point+nn*h).0);if tr[0]||pl!=Ok(Place::Outside){println!("      {f:?} {} t {t:.4e} {pl:?} truth {tr:?} cross {} at {point:?} uv {pr:?}",format!("{su:?}").chars().take(6).collect::<String>(),before!=after)}}else{println!("      {f:?} {hh:?}")}}}}}PINCH.store(false,SeqCst)}
#[derive(Default)] struct Tally{bodies:usize,pinched:usize,long:usize,asked:usize,misread:usize,left:usize,n:[usize;2],rows:[std::collections::BTreeMap<String,usize>;2]}
// one body, cut again: `truth` says where a point lies and how far it is from every surface
fn again(name:&str,x:&Body,truth:&dyn Fn(Point3)->(bool,f64),at:Rigid,size:f64,far:f64,more:usize,w:&mut G,t:&mut Tally){
 t.bodies+=1;let cr:f64=x.faces().flat_map(|f|crossed(x,f)).map(|c|c.2).fold(0.,f64::max);if cr>0.{t.pinched+=1}if cr>1e-6{t.long+=1}
 let mut aims=vec![];for i in 0..1500{let p=at.apply_point(Point3::ORIGIN+w.v([0.8,0.05,0.005,1.2][i%4]*size));let(want,room)=truth(p);if room<1e-7{continue}t.asked+=1;let(o,n)=(ask(x,p,false),ask(x,p,true));let good=if want{Inclusion::Inside}else{Inclusion::Outside};if o.is_some_and(|o|o!=good&&o!=Inclusion::Boundary){t.misread+=1;if room>5e-5&&aims.len()<4{aims.push((p,room))}}if n.is_some_and(|n|n!=good&&n!=Inclusion::Boundary){t.left+=1;println!("LEFT {name} {p:?} want {want} room {room:.1e}");if std::env::var("TR").is_ok()&&t.left<=4{trace(x,p,truth)}}}
 let mut go=|kind:usize,op:BooleanOp,k:K,pl:Rigid,w:&mut G,t:&mut Tally|{let b=k.body(50);let([o,n],fl)=both(op,x,&b,pl);t.n[kind]+=1;
  let same=match(&o,&n){(None,None)=>true,(Some(a),Some(b))=>format!("{a:?}")==format!("{b:?}"),_=>false};if same&&kind==1{*t.rows[kind].entry(if o.is_some(){"same, built"}else{"same, refused"}.into()).or_default()+=1;return}
  let inv=pl.inverse();let all=|p:Point3|{let(a,r)=truth(p);let d=k.d(inv.apply_point(p));(put(op,a,d<0.),r.min(d.abs()))};let s=k.size();
  let mut pts:Vec<Point3>=(0..400).map(|i|pl.apply_point(Point3::ORIGIN+w.v([1.1,0.9,0.5,1.5][i%4]*s))).collect();pts.extend((0..200).map(|_|at.apply_point(Point3::ORIGIN+w.v(1.1*size))));
  let say=|r:&Option<Body>|match r{None=>"refused",Some(y)=>if wrong(y,&all,&pts)>0{"WRONG"}else{"right"}};let(a,b)=(say(&o),say(&n));
  *t.rows[kind].entry(format!("{} -> {}{}",a,b,if same{" (same)"}else{""})).or_default()+=1;if !same{println!("D {name} {} {op:?} {k:?} at {:?} flips {fl} {a} -> {b}",["aimed","ordinary"][kind],pl.apply_point(Point3::ORIGIN))}else if a=="WRONG"{println!("SAMEWRONG {name} {op:?} {k:?}")}};
 for(p,room)in aims{for q in [0.08,0.3]{for op in [Subtract,Intersect,Unite]{go(0,op,K::Sph(room*q),Rigid::translation(p-Point3::ORIGIN),w,t)}}}
 for _ in 0..more{let r=size*w.l(0.05,0.9);let k=match w.k(4){0|1=>K::Cyl(r*0.4,4.*far),2=>K::Sph(r),_=>K::Box(r,r*w.u(0.3,2.),r*w.u(0.3,2.))};let c=at.apply_point(Point3::ORIGIN+w.v(0.8*size));let(z,xx)=(w.v(1.),w.v(1.));let Some(pl)=frame(c,z,xx)else{continue};let op=[Subtract,Unite,Intersect][w.k(3)];go(1,op,k,pl,w,t)}}
fn show(what:&str,t:&Tally){println!("TALLY {what} bodies {} pinched {} over-1um {} points {} misread {} left {} | aimed {} {:?} | ordinary {} {:?}",t.bodies,t.pinched,t.long,t.asked,t.misread,t.left,t.n[0],t.rows[0],t.n[1],t.rows[1])}
#[test] fn second(){let e=|k:&str,d:u64|std::env::var(k).map_or(d,|x|x.parse().unwrap());let(from,to,step,more)=(e("FROM",0),e("TO",60),e("STEP",1),e("MORE",4) as usize);let step_file=e("TRIP",0)==1;
 let mut t=Tally::default();let mut s=from;while s<to{let seed=s;s+=step;let mut g=G(Lcg::new(seed*9973+2715));let Some((a,ts))=layout((seed%6) as usize,&mut g)else{continue};if ts.is_empty(){continue}
  let ab=a.body(1);let tb:Vec<Body>=ts.iter().enumerate().map(|(i,t)|t.0.body(10+i as u128)).collect();let tools:Vec<Tool>=ts.iter().zip(&tb).enumerate().map(|(i,(t,b))|Tool{key:ToolKey(i as u128+1),body:b,place:t.1}).collect();let inv:Vec<Rigid>=ts.iter().map(|t|t.1.inverse()).collect();
  for(nm,op)in[("S",Subtract),("I",Intersect),("U",Unite)]{let Ok((x,_))=boolean(OpKey(100),op,&ab,&tools)else{continue};if x.faces().next().is_none(){continue}let x=if step_file{let Some(y)=trip(&x)else{continue};y}else{x};
   let truth=|p:Point3|{let d0=a.d(p);let ds:Vec<f64>=ts.iter().zip(&inv).map(|(t,i)|t.0.d(i.apply_point(p))).collect();(put(op,d0<0.,ds.iter().any(|d|*d<0.)),ds.iter().fold(d0.abs(),|m,d|m.min(d.abs())))};
   let mut w=G(Lcg::new(seed*31+7));again(&format!("{seed}{nm}"),&x,&truth,ts[0].1,ts[0].0.size(),a.size(),more,&mut w,&mut t);}}
 show(&format!("layouts {from}..{to}/{step} trip {step_file}"),&t);}
// a block's fillet whose edge line nearly touches a hole's rim
#[test] fn fillets(){use ryukei::blend::*;let e=|k:&str,d:u64|std::env::var(k).map_or(d,|x|x.parse().unwrap());let(from,to,step,more)=(e("FROM",0),e("TO",40),e("STEP",1),e("MORE",4) as usize);let mut t=Tally::default();let mut made=[0;3];
 let mut s=from;while s<to{let seed=s;s+=step;let mut w=G(Lcg::new(seed*77+5));let(a,b,c)=(0.04,0.03,0.01);let(r,h)=(w.u(0.001,0.006),w.u(0.002,0.006));let gap=w.l(3e-10,6e-8)*if w.k(3)==0{1.}else{-1.};
  let block=primitive::block(OpKey(1),a,b,c,&Rigid::IDENTITY).unwrap().0;let(hx,hy)=(r+h+gap,w.u(0.01,0.02));let hole=primitive::cylinder(OpKey(2),h,3.*c,&Rigid::translation(Vector3::new(hx,hy,-c))).unwrap().0;
  let edge=block.edges().find(|&e|{let g=block.edge(e).unwrap();let m=block.curve(g.curve).unwrap().point(0.5*(g.interval[0]+g.interval[1]));m.x.abs()<1e-12&&(m.z-c).abs()<1e-12}).unwrap();let name=block.edge(edge).unwrap().name;
  let Ok((f,_))=blend(OpKey(3),&block,&[EdgeBlend{edge:name,kind:BlendKind::Fillet{radius:r}}])else{made[0]+=1;continue};let Ok((x,_))=boolean(OpKey(4),Subtract,&f,&[Tool{key:ToolKey(1),body:&hole,place:Rigid::IDENTITY}])else{made[1]+=1;continue};made[2]+=1;
  let truth=|p:Point3|{let d=(-p.x).max(p.x-a).max((-p.y).max(p.y-b)).max((-p.z).max(p.z-c));let(u,v)=(r-p.x,p.z-(c-r));let round=u.hypot(v)-r;let d=if u>0.&&v>0.{d.max(round)}else{d};let hd=(p.x-hx).hypot(p.y-hy)-h;(d<0.&&hd>0.,d.abs().min(hd.abs()).min(round.abs()).min(p.x.abs()).min((p.z-c).abs()))};
  again(&format!("fillet{seed} gap {gap:.1e}"),&x,&truth,Rigid::translation(Vector3::new(r,hy,c)),0.7*r,a,more,&mut w,&mut t);}
 show(&format!("fillets {from}..{to}/{step} not filleted {} not cut {} made {}",made[0],made[1],made[2]),&t);}

// tools and targets tens of nanometres wide: cut once, both ways
#[test] fn tiny(){let e=|k:&str,d:u64|std::env::var(k).map_or(d,|x|x.parse().unwrap());let(from,to,step)=(e("FROM",0),e("TO",600),e("STEP",1));let mut rows=std::collections::BTreeMap::<String,usize>::new();let mut s=from;
 while s<to{let seed=s;s+=step;let mut w=G(Lcg::new(seed*131+11));let big=w.l(1e-6,0.02);let a=match w.k(5){0=>K::Sph(big),1=>K::Cyl(big,2.*big),2=>K::Cone(big,2.*big),3=>K::Tor(big,0.3*big),_=>K::Box(big,1.3*big,0.7*big)};
  let r=w.l(1e-8,5e-7);let l=if w.k(2)==0{r*w.u(1.,40.)}else{big*w.u(0.1,3.)};let k=match w.k(6){0=>K::Sph(r),1|2=>K::Cyl(r,l),3=>K::Cone(r,l),_=>K::Box(2.*r,l,big*w.u(0.05,2.))};
  let(p,n,t)=if let K::Box(x,y,z)=a{(Point3::new(x/2.,w.u(-0.4,0.4)*y,w.u(-0.4,0.4)*z),Vector3::new(1.,0.,0.),Vector3::new(0.,1.,0.))}else{a.at(w.u(0.,6.28),w.u(0.1,0.9))};
  let lean=w.l(0.003,1.5);let z=t*lean.cos()+n*lean.sin();let q=p+n*(r*w.u(-1.5,1.5));let x=w.v(1.);let Some(pl)=frame(q,z,x)else{continue};let(ab,kb)=(a.body(1),k.body(50));let inv=pl.inverse();
  for op in [Subtract,Intersect,Unite]{let([o,m],_)=both(op,&ab,&kb,pl);let h=|r:&Option<Body>|r.as_ref().map(|b|format!("{b:?}"));
   let all=|p:Point3|{let(d,f)=(a.d(p),k.d(inv.apply_point(p)));(put(op,d<0.,f<0.),d.abs().min(f.abs()))};let pts:Vec<Point3>=(0..300).map(|i|pl.apply_point(Point3::ORIGIN+w.v([1.5*r,6.*r,k.size()][i%3]))).collect();
   let say=|r:&Option<Body>|match r{None=>"refused",Some(y)=>if wrong(y,&all,&pts)>0{"WRONG"}else{"right"}};
   let row=if h(&o)==h(&m){if o.is_some(){"same, built"}else{"same, refused"}.to_string()}else{let r=format!("{} -> {}",say(&o),say(&m));println!("D tiny {seed} {op:?} {a:?} {k:?} {r}");r};*rows.entry(row).or_default()+=1;}}
 println!("TALLY tiny {from}..{to}/{step} {rows:?}");}
