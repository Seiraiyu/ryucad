import math,sys,re
from multiprocessing import Pool
sys.path.insert(0,'/tmp')
from ax import pose
GX=[(-0.8611363115940526,0.3478548451374538),(-0.3399810435848563,0.6521451548625461),(0.3399810435848563,0.6521451548625461),(0.8611363115940526,0.3478548451374538)]
def cases():
    c=[]
    for r,h in [(.001,.002),(.01,.02),(.1,.2),(.01,.005),(.01,.1)]:
        half=math.atan2(r,h)
        for k in range(-13,14):
            for ax in 'XY':
                for l in (.05,.1,.2,.3,.4): w=4*(r+h); c.append((r,h,(w,w,2*l),0.0,ax,half*k/10,0.0,0.0,l))
    for r,h in [(.0064,.3045),(.0041,.2202),(.0125,.5),(.002,.05)]:
        for k in range(12):
            for l in (.51,1.,2.,5.,10.,100.): w=4*(r+h); c.append((r,h,(w,w,2*l),k*.5236+.013,'X',0.0,0.0,0.0,l))
    M=2**64-1
    for seed in range(8000):
        st=[(seed*7919+77)&M]
        def u():
            st[0]=(st[0]*6364136223846793005+1442695040888963407)&M; return (st[0]>>11)/2**53
        ten=lambda x:math.exp(x*math.log(10))
        r=ten(-3+2*u()); q=ten(-1+2.7*u()); h=r*q
        if h>5: continue
        s=tuple(ten(-5+4.5*u()) for _ in range(3)); un=s[2]*(1.3*u()-.15)
        t=math.floor(4*u())*math.pi/2 if u()<.4 else 6.3*u()
        half=math.atan2(1,q); b=int(8*u()); lean=0. if b==0 else 1e-6*(u()-.5) if b==1 else 1.2*u() if b==2 else half if b==3 else half*(2.8*u()-1.4)
        ax='X' if u()<.5 else 'Y'; off=0. if u()<.75 else ten(-10+6*u()); sl=0. if u()<.5 else -s[1]*u()
        c.append((r,h,s,t,ax,lean,off,sl,un))
    return c
def disc(poly,R):
    A=0.; n=len(poly); R2=R*R
    for i in range(n):
        x1,y1=poly[i]; x2,y2=poly[(i+1)%n]; dx,dy=x2-x1,y2-y1; a=dx*dx+dy*dy
        if a==0: continue
        b=x1*dx+y1*dy; cr=x1*dy-y1*dx; D=R2*a-cr*cr
        sec=lambda ax,ay,bx,by:.5*R2*math.atan2(ax*by-ay*bx,ax*bx+ay*by)
        if D<=0: A+=sec(x1,y1,x2,y2); continue
        q=math.sqrt(D); t0=max(0.,(-b-q)/a); t1=min(1.,(-b+q)/a)
        if t0>=t1: A+=sec(x1,y1,x2,y2); continue
        if t0>0: A+=sec(x1,y1,x1+t0*dx,y1+t0*dy)
        A+=.5*cr*(t1-t0)
        if t1<1: A+=sec(x1+t1*dx,y1+t1*dy,x2,y2)
    return abs(A)
def one(a):
    i,(r,h,s,t,ax,le,off,sl,un)=a
    c,S=math.cos(le),math.sin(le); ct,st=math.cos(t),math.sin(t)
    def to(p):
        x,y,z=p[0],p[1]+sl,p[2]-un
        if ax=='X': y,z=c*y-S*z,S*y+c*z
        else: x,z=c*x+S*z,-S*x+c*z
        return ct*x-st*y+off,st*x+ct*y,z
    V=[to((s[0]*(k&1),s[1]*(k>>1&1),s[2]*(k>>2&1))) for k in range(8)]; E=[(a,a|1<<b) for a in range(8) for b in range(3) if not a>>b&1]
    def poly(z):
        P=[]
        for a,b in E:
            za,zb=V[a][2],V[b][2]
            if (za>z)!=(zb>z): f=(z-za)/(zb-za); P.append((V[a][0]+f*(V[b][0]-V[a][0]),V[a][1]+f*(V[b][1]-V[a][1])))
        if len(P)<3: return None
        mx=sum(p[0] for p in P)/len(P); my=sum(p[1] for p in P)/len(P); P.sort(key=lambda p:math.atan2(p[1]-my,p[0]-mx)); return P
    lo=max(-h,min(v[2] for v in V)); hi=min(0.,max(v[2] for v in V))
    if lo>=hi: return i,0.
    B={lo,hi}|{v[2] for v in V if lo<v[2]<hi}; d=h
    while d>1e-9:
        d*=.8
        if lo<-d<hi: B.add(-d)
    # and graded away from the top of the box, and between corners
    B=sorted(B); I=0.
    for a,b in zip(B,B[1:]):
        n=max(4,min(60,int(math.ceil((b-a)/(hi-lo)*200))))
        for k in range(n):
            m=a+(b-a)*(k+.5)/n; w=(b-a)/n/2
            for x,g in GX:
                z=m+w*x; P=poly(z)
                if P: I+=g*w*disc(P,-z*r/h)
    return i,I
if __name__=='__main__':
    c=cases(); print('cases',len(c)); idx=[int(x) for x in open('/tmp/only.B').read().split()]
    with Pool(4) as p, open('/tmp/truth.txt','w') as f:
        for i,I in p.imap_unordered(one,[(i,c[i]) for i in idx],chunksize=8):
            r,h,s=c[i][:3]; f.write(f'{i} {I!r} {math.pi*r*r*h/3!r} {s[0]*s[1]*s[2]!r}\n')
