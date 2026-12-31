// box [0,S]^3 (corner to be checked), cylinder radius r=S/5, length 3S, axis from (-S,.1S,S) along Rz(t)*Ry(90)*z = Rz(t) x
fn main(){ let s=0.01f64; let r=s/5.0; for (name,lo,hi) in [("0..S",0.0,s),("-S/2..S/2",-s/2.0,s/2.0)] { for deg in [3.0f64,5.0,7.0] { let t=deg.to_radians(); let (c,q)=(t.cos(),t.sin());
  for m in [2000usize,4000] { let mut v=0.0; // chords along z over x,y of the box
    for a in 0..m { let x=lo+(a as f64+0.5)/m as f64*(hi-lo); let mut row=0.0; for b in 0..m { let y=lo+(b as f64+0.5)/m as f64*(hi-lo); let (dx,dy)=(x+s,y-0.1*s); let u=dx*c+dy*q; if u<0.0||u>3.0*s {continue;} let w=-dx*q+dy*c; let d=r*r-w*w; if d<=0.0 {continue;} let d=d.sqrt(); row+=((s+d).min(hi)-(s-d).max(lo)).max(0.0);} v+=row; }
    let h=(hi-lo)/m as f64; print!("{name} {deg}: {:.5e}  ",v*h*h);} println!(); } } }
