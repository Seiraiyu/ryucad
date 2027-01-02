use ryu_board::geom::Point;
use ryu_board::model::Polarity;
use ryu_board::testing::Lcg;
use ryu_copper::pi::{Barrel, Paths, Problem, Sheet, Strip, Tap};
use ryu_copper::poly::{Rings, merge_layer};
type P=(f64,f64);
fn sd(p:P,a:P,b:P)->f64{let(dx,dy)=(b.0-a.0,b.1-a.1);let l=dx*dx+dy*dy;let t=if l==0.0{0.0}else{(((p.0-a.0)*dx+(p.1-a.1)*dy)/l).clamp(0.0,1.0)};((p.0-a.0-t*dx).powi(2)+(p.1-a.1-t*dy).powi(2)).sqrt()}
fn cr(a:P,b:P,c:P,d:P)->bool{let s=|a:P,b:P,p:P|(b.0-a.0)*(p.1-a.1)-(b.1-a.1)*(p.0-a.0);s(a,b,c)*s(a,b,d)<0.0&&s(c,d,a)*s(c,d,b)<0.0}
fn ss(a:P,b:P,c:P,d:P)->f64{if cr(a,b,c,d){return 0.0}sd(a,c,d).min(sd(b,c,d)).min(sd(c,a,b)).min(sd(d,a,b))}
enum S{R(usize,f64,f64,f64,f64),T(usize,Vec<P>,f64),V(Vec<usize>,P,f64)}
fn inr(p:P,r:&(f64,f64,f64,f64))->bool{p.0>=r.0&&p.0<=r.2&&p.1>=r.1&&p.1<=r.3}
fn gap(a:&S,b:&S)->f64{
 let on=|l:usize,s:&S|match s{S::R(k,..)|S::T(k,..)=>*k==l,S::V(k,..)=>k.contains(&l)};
 let segs=|s:&S|->(Vec<(P,P)>,f64,Option<(f64,f64,f64,f64)>){match s{S::R(_,x,y,z,w)=>(vec![((*x,*y),(*z,*y)),((*z,*y),(*z,*w)),((*z,*w),(*x,*w)),((*x,*w),(*x,*y))],0.0,Some((*x,*y,*z,*w))),S::T(_,p,w)=>(p.windows(2).map(|q|(q[0],q[1])).collect(),w/2.0,None),S::V(_,p,d)=>(vec![(*p,*p)],d/2.0,None)}};
 if !(0..3).any(|l|on(l,a)&&on(l,b)){return f64::INFINITY}
 let (x,y)=(segs(a),segs(b)); let mut m=f64::INFINITY;
 for p in &x.0{for q in &y.0{m=m.min(ss(p.0,p.1,q.0,q.1));}}
 if x.2.is_some_and(|r|inr(y.0[0].0,&r))||y.2.is_some_and(|r|inr(x.0[0].0,&r)){m=0.0}
 m-x.1-y.1}
fn main_case(seed:u64,aligned:bool,reach:i64,vias:bool)->Option<(usize,usize,Vec<String>)>{
 let mut g=Lcg::new(seed); let mut v=vec![]; let q=if aligned{100_000}else{1};
 let n=g.range(2,8);
 for _ in 0..n{ let l=g.range(0,if vias{2}else{1}) as usize; let c=|g:&mut Lcg|g.range(0,5_000_000);
  let k=g.range(0,if vias{10}else{7});
  if k<3{let(x,y)=(c(&mut g)/q*q,c(&mut g)/q*q);let w=g.range(300_000,2_000_000)/q*q;let h=g.range(300_000,2_000_000)/q*q;v.push(S::R(l,x as f64,y as f64,(x+w) as f64,(y+h) as f64));}
  else if k<7{let m=g.range(2,4);let p:Vec<P>=(0..m).map(|_|(c(&mut g) as f64,c(&mut g) as f64)).collect();v.push(S::T(l,p,(g.range(50_000,400_000)*2) as f64));}
  else{let a=g.range(0,1) as usize;let b=g.range(a as i64+1,2) as usize;v.push(S::V((a..=b).collect(),(c(&mut g) as f64,c(&mut g) as f64),(g.range(200_000,500_000)*2) as f64));}}
 let n=v.len(); let mut u:Vec<usize>=(0..n).collect(); fn f(u:&mut Vec<usize>,i:usize)->usize{let mut i=i;while u[i]!=i{i=u[i]}i}
 for i in 0..n{for j in 0..i{let d=gap(&v[i],&v[j]); let rr=matches!((&v[i],&v[j]),(S::R(..),S::R(..)));
   if d.abs()<10.0&&!(rr&&aligned){return None} if !aligned&&rr&&d<150_000.0{return None}
   if d<=1.0{let(a,b)=(f(&mut u,i),f(&mut u,j));u[a]=b;}}}
 let pt=|p:P|Point::new(p.0 as i64,p.1 as i64);
 let mut p=Problem{sheets:vec![],strips:vec![],barrels:vec![],sources:vec![],loads:vec![],cell_nm:100_000,reach_nm:reach,max_nodes:1_000_000};
 let mut taps=vec![];
 for l in 0..3{let parts:Vec<_>=v.iter().filter_map(|s|match s{S::R(k,x,y,z,w) if *k==l=>Some((Polarity::Positive,Rings{rings:vec![vec![pt((*x,*y)),pt((*z,*y)),pt((*z,*w)),pt((*x,*w))]],bound:0})),_=>None}).collect(); if !parts.is_empty(){p.sheets.push(Sheet{layer:l,copper:merge_layer(&parts,&[]),g_square:2000.0,origin:None})}}
 for s in &v{match s{S::R(l,x,y,z,w)=>taps.push(Some(Tap{at:pt(((x+z)/2.0,(y+w)/2.0)),layer:*l})),
  S::T(l,q,w)=>{p.strips.push(Strip{layer:*l,path:q.iter().map(|x|pt(*x)).collect(),width_nm:*w as i64,g_square:2000.0});taps.push(Some(Tap{at:pt(q[0]),layer:*l}))}
  S::V(l,q,d)=>{p.barrels.push(Barrel{at:pt(*q),land_nm:*d as i64,layers:l.clone(),g:vec![1000.0;l.len()-1]});taps.push(None)}}}
 let sp:Vec<Vec<f64>>=p.barrels.iter().map(|b|vec![1e5;b.g.len()]).collect();
 let w=Paths::new(&p,&sp)?; let (mut fals,mut miss,mut say)=(0,0,vec![]);
 for i in 0..n{for j in 0..i{let(Some(a),Some(b))=(taps[i],taps[j]) else{continue}; let t=f(&mut u,i)==f(&mut u,j); let d=w.distance(a,&[b]);
  if t!=d.is_some(){ if t{miss+=1}else{fals+=1} say.push(format!("seed {seed} {} {i}-{j} layers {} {} d {d:?}: {}",if t{"MISSED"}else{"FALSE"},a.layer,b.layer,v.iter().map(|s|match s{S::R(l,x,y,z,w)=>format!("R{l}[{x},{y},{z},{w}]"),S::T(l,p,w)=>format!("T{l}{p:?}w{w}"),S::V(l,p,d)=>format!("V{l:?}{p:?}d{d}")}).collect::<Vec<_>>().join(" ")));}
  if let (true,Some(d))=(t,d){let s=(((a.at.x-b.at.x) as f64).powi(2)+((a.at.y-b.at.y) as f64).powi(2)).sqrt(); if d+300_000.0<s*0.99{say.push(format!("SHORT seed {seed} {i}-{j} {d} < {s}"));fals+=1}}}}
 Some((fals,miss,say))}
#[test] fn rv_touch(){ let n:u64=std::env::var("RV_N").map(|s|s.parse().unwrap()).unwrap_or(20000);
 for (name,al,reach,vi) in [("aligned",true,1,false),("any",false,1,false),("vias reach 1nm",true,1,true),("vias reach .5mm",true,500_000,true)]{
  use rayon::prelude::*; let r:Vec<_>=(0..n).into_par_iter().filter_map(|s|main_case(s,al,reach,vi)).collect();
  let mut all:Vec<&String>=r.iter().flat_map(|x|&x.2).collect(); all.sort_by_key(|s|s.len());
  println!("{name}: cases {} false {} missed {}",r.len(),r.iter().map(|x|x.0).sum::<usize>(),r.iter().map(|x|x.1).sum::<usize>());
  for k in ["FALSE","MISSED","SHORT"]{for s in all.iter().filter(|s|s.contains(k)).take(3){println!("   {s}")}}}}
fn rt(l:usize,r:&[(i64,i64,i64,i64)])->Sheet{let ps:Vec<_>=r.iter().map(|&(x,y,z,w)|(Polarity::Positive,Rings{rings:vec![vec![Point::new(x,y),Point::new(z,y),Point::new(z,w),Point::new(x,w)]],bound:0})).collect();Sheet{layer:l,copper:merge_layer(&ps,&[]),g_square:2000.0,origin:None}}
fn pb(s:Vec<Sheet>,t:Vec<Strip>,b:Vec<Barrel>)->Problem{Problem{sheets:s,strips:t,barrels:b,sources:vec![],loads:vec![],cell_nm:100_000,reach_nm:500_000,max_nodes:1_000_000}}
fn way(p:&Problem,a:(i64,i64,usize),b:(i64,i64,usize))->Option<f64>{let sp:Vec<Vec<f64>>=p.barrels.iter().map(|b|vec![1e5;b.g.len()]).collect();Paths::new(p,&sp).unwrap().distance(Tap{at:Point::new(a.0,a.1),layer:a.2},&[Tap{at:Point::new(b.0,b.1),layer:b.2}])}
#[test] fn rv_min(){
 // a via's land over the gap between two pours (0.3 mm), touching both
 let v=|land,at:(i64,i64),n:usize|Barrel{at:Point::new(at.0,at.1),land_nm:land,layers:(0..n).collect(),g:vec![1000.0;n-1]};
 let p=pb(vec![rt(0,&[(0,0,2_000_000,2_000_000),(2_300_000,0,4_000_000,2_000_000)])],vec![],vec![v(600_000,(2_150_000,1_000_000),2)]);
 println!("land over two pours, left to right: {:?}",way(&p,(1_000_000,1_000_000,0),(3_000_000,1_000_000,0)));
 // the same bridged by a track's side, 0.5 wide
 let p=pb(vec![rt(0,&[(0,0,2_000_000,2_000_000),(2_300_000,0,4_000_000,2_000_000)])],vec![Strip{layer:0,path:vec![Point::new(2_150_000,-1_000_000),Point::new(2_150_000,3_000_000)],width_nm:500_000,g_square:2000.0}],vec![]);
 println!("track along the gap of two pours: {:?}",way(&p,(1_000_000,1_000_000,0),(3_000_000,1_000_000,0)));
 // plated pad: its pad on layer 0, a plane with an antipad on layer 1
 for c in [300_000i64,400_000,450_000,600_000]{let big=3_000_000;let p=pb(vec![rt(0,&[(-300_000,-300_000,300_000,300_000)]),rt(1,&[(-big,-big,-c,big),(c,-big,big,big),(-c,-big,c,-c),(-c,c,c,big)])],vec![],vec![v(0,(0,0),2)]);println!("plated pad, plane {c} nm from the centre: {:?}",way(&p,(0,0,0),(2_000_000,0,1)));}
 // a land near the corner of one sheet (touching) with another sheet closer in centre but not touching
 for gap in [20_000i64,40_000,60_000,90_000]{let p=pb(vec![rt(0,&[(0,0,1_000_000,1_000_000),(1_500_000+gap,0,2_500_000+gap,1_000_000)])],vec![Strip{layer:0,path:vec![Point::new(1_250_000,-1_000_000),Point::new(1_250_000,2_000_000)],width_nm:500_000,g_square:2000.0}],vec![]);println!("track touching the left pour, {gap} nm short of the right: right {:?} left {:?}",way(&p,(1_250_000,-1_000_000,0),(2_000_000,500_000,0)),way(&p,(1_250_000,-1_000_000,0),(500_000,500_000,0)));}
}
#[test] fn rv_strips(){ // tracks and vias only
 use rayon::prelude::*; let n:u64=std::env::var("RV_N").map(|s|s.parse().unwrap()).unwrap_or(20000);
 let r:Vec<_>=(1_000_000..1_000_000+4*n).into_par_iter().filter_map(|s|main_case(s,true,1,true)).collect();
 let bad:Vec<&String>=r.iter().flat_map(|x|&x.2).collect(); println!("vias reach 1: {} cases, {} bad, of them without a sheet {}",r.len(),bad.len(),bad.iter().filter(|s|!s.contains("R0")&&!s.contains("R1")&&!s.contains("R2")).count());
 let mut b:Vec<_>=bad.iter().filter(|s|s.contains("FALSE")||s.contains("SHORT")).collect(); b.sort_by_key(|s|s.len()); for s in b.iter().take(3){println!("   {s}")}}
