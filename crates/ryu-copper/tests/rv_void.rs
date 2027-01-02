use rayon::prelude::*; use ryu_board::geom::Point; use ryu_board::model::Polarity; use ryu_board::testing::Lcg;
use ryu_copper::pi::{Barrel,Paths,Problem,Sheet,Strip,Tap}; use ryu_copper::poly::{Rings,merge_layer};
type P=(f64,f64); const N:usize=50; const Q:f64=100_000.0;
fn sd(p:P,a:P,b:P)->f64{let d=(b.0-a.0,b.1-a.1);let l=d.0*d.0+d.1*d.1;let t=if l==0.0{0.0}else{(((p.0-a.0)*d.0+(p.1-a.1)*d.1)/l).clamp(0.0,1.0)};((p.0-a.0-t*d.0).powi(2)+(p.1-a.1-t*d.1).powi(2)).sqrt()}
fn cr(a:P,b:P,c:P,d:P)->bool{let s=|a:P,b:P,p:P|(b.0-a.0)*(p.1-a.1)-(b.1-a.1)*(p.0-a.0);s(a,b,c)*s(a,b,d)<0.0&&s(c,d,a)*s(c,d,b)<0.0}
fn ss(a:P,b:P,c:P,d:P)->f64{if cr(a,b,c,d){0.0}else{sd(a,c,d).min(sd(b,c,d)).min(sd(c,a,b)).min(sd(d,a,b))}}
fn cell(a:P,b:P,i:usize,j:usize)->f64{let(x,y,z,w)=(i as f64*Q,j as f64*Q,(i+1) as f64*Q,(j+1) as f64*Q);if a.0>=x&&a.0<=z&&a.1>=y&&a.1<=w{return 0.0} ss(a,b,(x,y),(z,y)).min(ss(a,b,(z,y),(z,w))).min(ss(a,b,(z,w),(x,w))).min(ss(a,b,(x,w),(x,y)))}
fn rt(u:&[usize],mut i:usize)->usize{while u[i]!=i{i=u[i]}i}
fn case(seed:u64)->Option<Vec<String>>{ let mut g=Lcg::new(seed); let mut fill=vec![vec![false;N*N];2]; let mut sheets=vec![];
 for l in 0..2{ let mut parts=vec![]; for k in 0..g.range(3,9){ let neg=k>0&&g.range(0,4)>0; let (x,y)=(g.range(0,40),g.range(0,40)); let (w,h)=if k==0{(40,40)}else if neg{(g.range(2,16),g.range(2,16))}else{(g.range(2,20),g.range(2,20))}; let (z,t)=((x+w).min(50),(y+h).min(50));
   for j in y..t{for i in x..z{fill[l][j as usize*N+i as usize]=!neg}}
   let q=|a:i64,b:i64|Point::new(a*100_000,b*100_000); parts.push((if neg{Polarity::Negative}else{Polarity::Positive},Rings{rings:vec![vec![q(x,y),q(z,y),q(z,t),q(x,t)]],bound:0}));}
  sheets.push(Sheet{layer:l,copper:merge_layer(&parts,&[]),g_square:2000.0,origin:None}); }
 // components of cells; corner-only contact is left out
 let mut u:Vec<usize>=(0..2*N*N+12).collect();
 for l in 0..2{let f=&fill[l];for j in 0..N{for i in 0..N{let c=j*N+i;if f[c]{if i+1<N&&f[c+1]{let(a,b)=(rt(&u,l*N*N+c),rt(&u,l*N*N+c+1));u[a]=b} if j+1<N&&f[c+N]{let(a,b)=(rt(&u,l*N*N+c),rt(&u,l*N*N+c+N));u[a]=b}}
   if i+1<N&&j+1<N{let(a,b,d,e)=(f[c],f[c+1],f[c+N],f[c+N+1]); if (a&&e&&!b&&!d)||(b&&d&&!a&&!e){return None}}}}}
 let n=g.range(1,6) as usize; let mut it:Vec<(Vec<usize>,Vec<P>,f64,bool)>=vec![];
 for _ in 0..n{ let c=|g:&mut Lcg|(g.range(0,5_000_000) as f64,g.range(0,5_000_000) as f64);
  if g.range(0,2)==0{it.push((vec![0,1],vec![c(&mut g)],g.range(150_000,500_000) as f64*2.0,true))}else{it.push((vec![g.range(0,1) as usize],(0..g.range(2,4)).map(|_|c(&mut g)).collect(),g.range(70_001,300_000) as f64*2.0,false))}}
 let seg=|v:&Vec<P>|->Vec<(P,P)>{if v.len()==1{vec![(v[0],v[0])]}else{v.windows(2).map(|w|(w[0],w[1])).collect()}};
 for (k,a) in it.iter().enumerate(){ for &l in &a.0{for j in 0..N{for i in 0..N{if !fill[l][j*N+i]{continue} let d=seg(&a.1).iter().map(|s|cell(s.0,s.1,i,j)).fold(f64::MAX,f64::min)-a.2/2.0; if d.abs()<10.0{
     // near touching this cell: fine only when a neighbour is well under
     return None} if d<0.0{let(x,y)=(rt(&u,2*N*N+k),rt(&u,l*N*N+j*N+i));u[x]=y}}}}
  for m in 0..k{let b=&it[m]; if !a.0.iter().any(|l|b.0.contains(l)){continue} let mut d=f64::MAX; for s in seg(&a.1){for t in seg(&b.1){d=d.min(ss(s.0,s.1,t.0,t.1))}} d-=(a.2+b.2)/2.0; if d.abs()<10.0{return None} if d<0.0{let(x,y)=(rt(&u,2*N*N+k),rt(&u,2*N*N+m));u[x]=y}}}
 let mut p=Problem{sheets,strips:vec![],barrels:vec![],sources:vec![],loads:vec![],cell_nm:100_000,reach_nm:500_000,max_nodes:1_000_000}; let mut taps:Vec<(usize,Tap)>=vec![];
 let pt=|q:P|Point::new(q.0 as i64,q.1 as i64);
 for (k,a) in it.iter().enumerate(){if a.3{p.barrels.push(Barrel{at:pt(a.1[0]),land_nm:a.2 as i64,layers:a.0.clone(),g:vec![1000.0]})}else{p.strips.push(Strip{layer:a.0[0],path:a.1.iter().map(|q|pt(*q)).collect(),width_nm:a.2 as i64,g_square:2000.0});taps.push((2*N*N+k,Tap{at:pt(a.1[0]),layer:a.0[0]}))}}
 let mut seen=std::collections::BTreeSet::new(); for l in 0..2{let f=&fill[l];let mut s2=std::collections::BTreeSet::new();let mut base:Vec<usize>=(0..N*N).collect();for j in 0..N{for i in 0..N{let c=j*N+i;if f[c]{if i+1<N&&f[c+1]{let(a,b)=(rt(&base,c),rt(&base,c+1));base[a]=b}if j+1<N&&f[c+N]{let(a,b)=(rt(&base,c),rt(&base,c+N));base[a]=b}}}}
  for c in 0..N*N{if f[c]&&s2.insert(rt(&base,c)){seen.insert((l,c));}}}
 for (l,c) in seen{taps.push((l*N*N+c,Tap{at:Point::new((c%N) as i64*100_000+50_000,(c/N) as i64*100_000+50_000),layer:l}))}
 let sp:Vec<Vec<f64>>=p.barrels.iter().map(|_|vec![1e5]).collect(); let w=Paths::new(&p,&sp)?; let mut out=vec![];
 for i in 0..taps.len(){for j in 0..i{let t=rt(&u,taps[i].0)==rt(&u,taps[j].0);let d=w.distance(taps[i].1,&[taps[j].1]);if t!=d.is_some(){out.push(format!("seed {seed} {} {:?} {:?} d {d:?} items {it:?}",if t{"MISSED"}else{"FALSE"},taps[i].1,taps[j].1))}}} Some(out)}
#[test] fn rv_void(){let n:u64=std::env::var("RV_N").map(|s|s.parse().unwrap()).unwrap_or(4000);let r:Vec<_>=(0..n).into_par_iter().filter_map(case).collect();let b:Vec<&String>=r.iter().flatten().collect();println!("cases {} bad {} missed {}",r.len(),b.len(),b.iter().filter(|s|s.contains("MISSED")).count());let mut b=b;b.sort_by_key(|s|s.len());for s in b.iter().take(6){println!("  {}",&s[..s.len().min(420)])}}
