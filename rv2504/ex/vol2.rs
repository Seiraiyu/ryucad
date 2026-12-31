// exact chords along z, midpoint rule over x, y
fn main(){ for n in [6000usize,12000] {
 let w=0.0157; let h=2.0*w/n as f64; let r=0.003125f64;
 let rows=|lo:usize,hi:usize|{ let mut c=0.0;let mut m=0.0; for i in lo..hi { let x=-w+(i as f64+0.5)*h; for j in 0..n { let yb=0.00234375f64; let nl=n*57/100; let (y,hy)=if j<nl {let hy=(yb+w)/nl as f64;(-w+(j as f64+0.5)*hy,hy)} else {let hy=(w-yb)/(n-nl) as f64;(yb+((j-nl) as f64+0.5)*hy,hy)}; let k=hy/h;
  let q=x.hypot(y)-0.0125; let d=r*r-q*q; if d<=0.0 {continue;} let t=d.sqrt(); let a=(-t,t); m+=2.0*t*k;
  let mut iv:Vec<(f64,f64)>=vec![]; let mut push=|l:f64,u:f64|{let(l,u)=(l.max(a.0),u.min(a.1)); if u>l {iv.push((l,u));}};
  if (x+0.0078125).hypot(y+0.015625)<=0.021875 { push(-0.008125,0.008125); }
  let e=0.0171875f64*0.0171875-(x-0.00234375)*(x-0.00234375); if e>0.0&&y>=0.00234375&&y<=0.01796875 { push(0.0015625-e.sqrt(),0.0015625+e.sqrt()); }
  let s=(x+0.00625).hypot(y+0.01171875)-0.0046875; let g=0.001171875f64*0.001171875-s*s; if g>0.0 { push(0.003125-g.sqrt(),0.003125+g.sqrt()); }
  iv.sort_by(|a,b|a.0.total_cmp(&b.0)); let mut end=a.0; for (l,u) in iv { let l=l.max(end); if u>l {c+=(u-l)*k; end=u;} } } } (c*h*h,m*h*h)};
 let k=6; let v:Vec<(f64,f64)>=std::thread::scope(|s|{let v:Vec<_>=(0..k).map(|t|{let rows=&rows; s.spawn(move||rows(t*n/k,(t+1)*n/k))}).collect(); v.into_iter().map(|h|h.join().unwrap()).collect()});
 let (c,m)=v.iter().fold((0.0,0.0),|a,b|(a.0+b.0,a.1+b.1)); println!("{n}: common {c:.10e} left {:.10e} target {m:.10e} (formula {:.10e})",m-c,2.0*std::f64::consts::PI.powi(2)*0.0125*r*r); } }
