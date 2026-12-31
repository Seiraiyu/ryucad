import math,sys
sys.path.insert(0,'/tmp/rv2504'); from ind import R
def U(q,a,b): return a+(b-a)*q.n()
def L(q,a,b): return math.exp(math.log(a)+(math.log(b)-math.log(a))*q.n())
def half(q,a,b): return math.floor(U(q,a,b)*2000+0.5)/2000
def cross(a,b): return [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]
def mix(a,x,b,y): return [a[i]*x+b[i]*y for i in range(3)]
def dot(a,b): return sum(x*y for x,y in zip(a,b))
def unit(a): l=math.sqrt(dot(a,a)); return [x/l for x in a]
def case(kind,i):
    q=R(i*7919+13); r=half(q,.002,.05) if q.k(2)==0 else L(q,.001,.08); h=half(q,.5*r+.001,3*r+.002)
    if kind=='tor': b=max(r*[.2,.25,.4][q.k(3)],.0005)
    t=q.k(8)*(math.pi/4) if q.k(2)==0 else U(q,0,6.28); u=.5 if q.k(3)==0 else U(q,.05,.95); s,c=math.sin(t),math.cos(t); tt=[-s,c,0.]
    if kind=='sphere': z=2*u-1; w=math.sqrt(max(0,1-z*z)); nn=[w*c,w*s,z]; p=[x*r for x in nn]
    else: p=[r*c,r*s,u*h]; nn=[c,s,0.]
    bb=cross(nn,tt); a=[0.,math.pi/2,U(q,0,3.1)][q.k(3)]
    return q,r,h,p,nn,tt,bb,a
def build(kind,i):
    # note: Rust builds the arrays before indexing, so every draw in them happens first
    q=R(i*7919+13); r=half(q,.002,.05) if q.k(2)==0 else L(q,.001,.08); h=half(q,.5*r+.001,3*r+.002)
    t=q.k(8)*(math.pi/4) if q.k(2)==0 else U(q,0,6.28); u=.5 if q.k(3)==0 else U(q,.05,.95); s,c=math.sin(t),math.cos(t); tt=[-s,c,0.]
    if kind=='sphere': z=2*u-1; w=math.sqrt(max(0,1-z*z)); nn=[w*c,w*s,z]; p=[x*r for x in nn]
    else: p=[r*c,r*s,u*h]; nn=[c,s,0.]
    bb=cross(nn,tt); A=[0.,math.pi/2,U(q,0,3.1)]; a=A[q.k(3)]; along=mix(tt,math.cos(a),bb,math.sin(a)); side=cross(nn,along)
    G=[0.,math.pi/2,-math.pi/2,math.pi,U(q,-3.1,3.1)]; g=G[q.k(5)]+(0. if q.k(2)==0 else U(q,-.5,.5)); x=mix(nn,math.cos(g),side,math.sin(g))
    z=unit(along); x=unit(mix(x,1,z,-dot(x,z))); y=cross(z,x); e=[x,y,z]
    w=[L(q,.02,1.2)*r,L(q,.02,1.2)*r,L(q,.05,1.5)*r]
    if q.k(8)==0: off=0.
    else: m=L(q,1e-9,1e-3); off=m*(1. if q.k(2)==0 else -1.)
    B=[0.,.5*w[2],U(q,0,1)*w[2],L(q,1e-8,1e-3)]; back=B[q.k(4)]
    o=[p[k]+nn[k]*off-z[k]*back for k in range(3)]
    return r,h,o,e,w,off,back
def sdf(kind,r,h,P):
    q=math.hypot(P[0],P[1])
    return math.hypot(q,P[2])-r if kind=='sphere' else max(q-r,-P[2],P[2]-h)
def shared(kind,r,h,o,e,w,cap=150000):
    vb=w[0]*w[1]*w[2]; W=math.sqrt(sum(x*x for x in w)); cells=[(.5,.5,.5)]; hh=.5; v=0; n=0
    while True:
        rad=W*hh; cv=vb*(2*hh)**3; left=[]
        for c in cells:
            P=[o[k]+sum(e[j][k]*w[j]*c[j] for j in range(3)) for k in range(3)]; d=sdf(kind,r,h,P)
            if d<-rad: v+=cv
            elif d<=rad: left.append((c,d))
        if not left or len(left)>cap or hh<1e-10: return v,v+len(left)*cv,v+sum(cv*min(1,max(0,.5-d/rad)) for _,d in left)
        hh/=2; cells=[(c[0]+a*hh,c[1]+b*hh,c[2]+g*hh) for c,_ in left for a in(-1,1) for b in(-1,1) for g in(-1,1)]
if __name__=='__main__':
    for kind,i in [('cyl',232),('cyl',294),('sphere',294)]:
        r,h,o,e,w,off,back=build(kind,i); C=[sdf(kind,r,h,[o[k]+sum(e[j][k]*w[j]*c[j] for j in range(3)) for k in range(3)]) for c in [(a,b,d) for a in(0,1) for b in(0,1) for d in(0,1)]]
        print(kind,i,'r',r,'h',h,'w',w,'off',off,'back',back); print('   corners outside by',['%.3e'%x for x in C]); lo,hi,mid=shared(kind,r,h,o,e,w); print('   box',w[0]*w[1]*w[2],'shared between',lo,'and',hi,'about',mid)
