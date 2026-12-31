import math,random,sys
M=(1<<64)-1
class R:
    def __init__(s,x): s.x=x&M
    def n(s):
        s.x=(s.x+0x9e3779b97f4a7c15)&M; z=s.x; z=((z^(z>>30))*0xbf58476d1ce4e5b9)&M; z=((z^(z>>27))*0x94d049bb133111eb)&M; return ((z^(z>>31))>>11)/float(1<<53)
    def k(s,n): return min(int(s.n()*n),n-1)
    def of(s,a): return a[s.k(len(a))]
def case(kind,i):
    q=R(i*104729+7); r=q.of([.002,.005,.0125,.02,.05]); h=r*q.of([1.,2.,3.]); cnt=2+q.k(2); f=[.1,.2,.25,.3,.5,.6,.75,.8,1.,1.25,1.5,2.]; T=[]
    for t in range(cnt):
        turn=q.of([0.,0.,0.,1.,2.,.5])*math.pi/2
        if q.k(4)==0:
            r2=r*q.of(f); h2=r*q.of(f); at=[r*q.of([0.,.5,1.,-1.,.75]),r*q.of([0.,0.,.5]),r*q.of([0.,-.5,.5,1.])]; T.append(('cyl',turn,(r2,h2),at))
        else:
            w=[r*q.of(f) for _ in range(3)]; at=[0]*3
            for j in range(3):
                top=h if j==2 and kind not in('sphere','tor') else r; k=q.k(8)
                at[j]={0:0.,1:0.,2:-w[j],3:-w[j]/2,4:-w[j]/2,5:top,6:top-w[j]}.get(k) if k<7 else r*q.of([.6,.75,-.75,.25,.5])
            T.append(('box',turn,w,at))
    return r,h,T
def intool(t,x,y,z):
    k,a,s,at=t; c,d=math.cos(a),math.sin(a); X=c*x+d*y-at[0]; Y=-d*x+c*y-at[1]; Z=z-at[2]
    return (0<X<s[0] and 0<Y<s[1] and 0<Z<s[2]) if k=='box' else (X*X+Y*Y<s[0]**2 and 0<Z<s[1])
def ina(kind,r,h,x,y,z):
    q=math.hypot(x,y)
    if kind=='cyl': return q<r and 0<z<h
    if kind=='fru': return 0<z<h and q<r-(r/2)*z/h
    return math.hypot(q-r,z)<r/4
if __name__=='__main__':
    for kind,i,vint in [('cyl',1751,4.224966884612699e-6),('fru',351,4.203041952280956e-6),('tor',75,3.9358161954893045e-9)]:
        r,h,T=case(kind,i); print(kind,i,'r',r,'h',h)
        for t in T: print('   ',t[0],'turn',round(math.degrees(t[1]),3),t[2],t[3])
        R0=r*1.25 if kind=='tor' else r; z0,z1=(-r/4,r/4) if kind=='tor' else (0,h); N=130; c=0; cell=(2*R0/N)**2*((z1-z0)/N)
        for a in range(N):
            x=-R0+2*R0*(a+.5)/N
            for b in range(N):
                y=-R0+2*R0*(b+.5)/N
                if math.hypot(x,y)>R0: continue
                for e in range(N):
                    z=z0+(z1-z0)*(e+.5)/N
                    if ina(kind,r,h,x,y,z) and any(intool(t,x,y,z) for t in T): c+=1
        print('   shared by count',c*cell,' main',vint,' off %.2f%%'%(100*(c*cell/vint-1)))
