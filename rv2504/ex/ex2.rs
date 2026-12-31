type V=[f64;3];
fn dot(a:V,b:V)->f64{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
// chord [t0,t1] in the solid along p + t d (unit d), solid convex
fn chord(k:u8,r:f64,b:f64,h:f64,p:V,d:V,l:f64)->f64{
    let (mut lo,mut hi)=(0.0f64,l);
    if k==0 { let bq=dot(p,d); let c=dot(p,p)-r*r; let q=bq*bq-c; if q<=0.0{return 0.0;} let q=q.sqrt(); lo=lo.max(-bq-q); hi=hi.min(-bq+q); return (hi-lo).max(0.0); }
    // 0<=z<=h, x^2+y^2 <= (r+m z)^2
    let m=(b-r)/h;
    if d[2].abs()<1e-15 { if p[2]<0.0||p[2]>h {return 0.0;} } else { let (u,v)=((0.0-p[2])/d[2],(h-p[2])/d[2]); lo=lo.max(u.min(v)); hi=hi.min(u.max(v)); }
    if hi<=lo {return 0.0;}
    let rr=r+m*p[2]; let md=m*d[2];
    let a=d[0]*d[0]+d[1]*d[1]-md*md; let bq=p[0]*d[0]+p[1]*d[1]-rr*md; let c=p[0]*p[0]+p[1]*p[1]-rr*rr;
    let q=bq*bq-a*c;
    if a>0.0 { if q<=0.0 {return 0.0;} let q=q.sqrt(); lo=lo.max((-bq-q)/a); hi=hi.min((-bq+q)/a); }
    else { if q<=0.0 {return hi-lo;} let q=q.sqrt(); let (x,y)=((-bq+q)/a,(-bq-q)/a); let (x,y)=(x.min(y),x.max(y)); return (hi.min(x)-lo).max(0.0)+(hi-lo.max(y)).max(0.0); }
    (hi-lo).max(0.0)
}
fn main(){
    // k r b h w corner axes
    let cases:[(&str,u8,f64,f64,f64,V,V,[V;3]);1]=[("cyl 294",1,0.008435433685164782,0.008435433685164782,0.019,[0.005893786612268336, 0.00042081660598188405, 0.0006094485278858214],[5.165215066979727e-19, 0.008435436356957697, 0.01498002517037658],[[6.119378702438979e-17, 0.9993703828237707, -0.03548010618177748], [-2.1725299234461007e-18, -0.03548010618177748, -0.9993703828237707], [-1.0, 6.123233995736766e-17, 0.0]])];
    let pi=std::f64::consts::PI;
    for (n,k,r,b,h,w,o,e) in cases {
        let body=if k==0{4.0/3.0*pi*r*r*r}else{pi*h/3.0*(r*r+r*b+b*b)}; let bx=w[0]*w[1]*w[2];
        // whether each corner is in the solid, as depth outside
        for ax in [0usize,1,2] { let (i,j)=((ax+1)%3,(ax+2)%3); let mut res=vec![];
          for m in [1500usize,3000] { let mut s=0.0; for a in 0..m { let mut row=0.0; let u=(a as f64+0.5)/m as f64*w[i]; for c in 0..m { let v=(c as f64+0.5)/m as f64*w[j];
            let p=[0,1,2].map(|q|o[q]+u*e[i][q]+v*e[j][q]); row+=chord(k,r,b,h,p,e[ax],w[ax]); } s+=row; } res.push(s*w[i]*w[j]/(m*m) as f64); }
          println!("{n} along {ax}: common {:.9e} {:.9e}  united {:.9e} left {:.9e} | box {bx:.9e} body {body:.9e}",res[0],res[1],body+bx-res[1],body-res[1]); }
    }
}
