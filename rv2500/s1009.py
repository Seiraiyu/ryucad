from math import *
M=(1<<64)-1
class R:
    def __init__(s,x): s.x=x&M
    def n(s):
        s.x=(s.x+0x9e3779b97f4a7c15)&M; z=s.x; z=((z^(z>>30))*0xbf58476d1ce4e5b9)&M; z=((z^(z>>27))*0x94d049bb133111eb)&M; return ((z^(z>>31))>>11)/(1<<53)
    def u(s,a,b): return a+(b-a)*s.n()
    def l(s,a,b): return exp(s.u(log(a),log(b)))
    def k(s,n): return int(s.n()*n)
es=[0.0,1e-9,3e-9,8e-9,1.2e-8,2e-8,5e-8,1e-7,1e-6,1e-5]
def pose(s):
    q=R(s*104729+3); r=[0.01,0.05,0.1,0.0137][q.k(4)]; e=es[q.k(10)]; e*=[1,-1][q.k(2)]; tn=0.0 if q.k(3)==0 else q.u(0,6.28)
    w=r*q.l(1e-2,.9); d=r*q.l(1e-2,1.2); dy=[.5,0,.3,1][q.k(4)]*d; inner=q.k(2)==0
    i=[.25,.5,.6,.8]; 
    x5=q.u(.05,.95); x0=r*(i+[x5])[q.k(5)]
    top=sqrt(r*r-x0*x0); l=top*q.l(.05,1.5); lid=q.k(2)==0; z0=top-l+e if lid else -top+e
    return r,e,tn,w,d,dy,inner,x0,top,l,lid,z0
r,e,tn,w,d,dy,inner,x0,top,l,lid,z0=pose(1009); print(pose(1009))
xs=(x0-w,x0) if inner else (x0,x0+w); ys=(-dy,d-dy); zs=(z0,z0+l)
print('box x',xs,'y',ys,'z',zs)
for x in xs:
    for y in ys:
        for z in zs: print('corner',round(x,6),round(y,6),round(z,6),'outside by nm' ,(sqrt(x*x+y*y+z*z)-r)*1e9)
n=300;inn=0
for i in range(n):
    for j in range(n):
        x=xs[0]+w*(i+.5)/n;y=ys[0]+d*(j+.5)/n;h2=r*r-x*x-y*y
        if h2>0: h=sqrt(h2); inn+=max(0,min(h,zs[1])-max(-h,zs[0]))
print('volume',w*d*l,'inside',inn*w*d/n/n)
