import math,glob,re,sys
SW,PART,P=sys.argv[1],int(sys.argv[2]),int(sys.argv[3]); V={'B':sys.argv[4],'L':sys.argv[5]}
def add(*v): return tuple(map(sum,zip(*v)))
def mul(a,k): return tuple(x*k for x in a)
def cross(a,b): return (a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0])
s3,c3=math.sin(.3),math.cos(.3); out=(c3,s3,0);rnd=(-s3,c3,0);up=(0,0,1);r=.05
SZ={'slim':(.0009,.011,.0065),'cube':(.004,.004,.004)}
def vol(kind,gn,phi,nm,bn,N=60):
    n=out if kind=='cyl' else add(mul(out,math.cos(.4)),mul(up,math.sin(.4)))
    p=add(mul(out,r),mul(n,.015)) if kind=='tor' else mul(n,r)
    t=cross(n,rnd) if kind=='tor' else rnd; u=cross(n,t); sz=SZ[gn]
    x=add(mul(n,math.cos(phi)),mul(u,math.sin(phi))); z=add(mul(n,math.sin(phi)),mul(u,-math.cos(phi)))
    c=0; e=0; w,sh={'swallow':(.03,0),'ends':(.03,.015),'clear':(.004,-.02)}[bn]
    dot=lambda a,b:sum(i*j for i,j in zip(a,b))
    for i in range(N):
        for j in range(N):
            for k in range(N):
                # y runs along +t either way
                q=add(p,mul(n,nm*1e-9),mul(x,-sz[0]*((i+.5)/N)**2),mul(t,sz[1]*(j+.5)/N),mul(z,-sz[2]*((k+.5)/N)**2)); g=4*(i+.5)/N*(k+.5)/N
                d=add(q,mul(p,-1))
                if abs(dot(d,u))<w/2 and abs(dot(d,n))<w/2 and abs(dot(d,t)-sz[1]/2-sh)<w/2: continue
                e+=g; h=math.hypot(q[0],q[1])
                c+= g*(h<r and abs(q[2])<.1) if kind=='cyl' else g*(h*h+q[2]**2<r*r) if kind=='sphere' else g*((h-r)**2+q[2]**2<.015**2)
    V=sz[0]*sz[1]*sz[2]; return V*c/N**3,V*(e-c)/N**3,V
A={'sphere':4/3*math.pi*r**3,'cyl':math.pi*r*r*.2,'tor':2*math.pi**2*r*.015**2}
seen={}
D={v:{} for v in 'BL'}
for v in 'BL':
    for f in glob.glob(f'/tmp/s2344/{SW}/sw-{V[v]}-*'):
        for l in open(f):
            w=l.rstrip().split(' | ')
            if len(w)==5: D[v][w[0]]=w[1:]
import collections; T=collections.Counter()
def num(s):
    m=re.search(r' v(\S+)',s); return float(m[1]) if m else None
n=0
for k in sorted(D['B']):
    if k not in D['L']: continue
    _,kind,gn,phi,nm,bn,op=k.split(); key=(kind,gn,phi,nm,bn)
    if key not in seen:
        n+=1
        if n%P!=PART: seen[key]=None
        else: seen[key]=vol(kind,gn,float(phi[3:]),float(nm[:-2]),bn,40)
    if not seen[key]: continue
    I,O,V_=seen[key]; big=num(D['B'][k][1])
    if big is None: T[kind,'no reference']+=1; continue
    want=big+{'int':I,'sub':-I,'uni':O}[op]
    tol=min(.01*V_,max(.25*O,3e-12)) if O>0 else .01*V_
    if op!='uni': tol=max(tol,2e-3*I) if False else tol
    if op!='uni' and abs(I+O-V_)<1e-6*V_+.02*V_: want=big+(V_-O if op=='int' else O-V_)
    def j(s):
        if num(s) is None: return 'refused'
        return 'right' if abs(num(s)-want)<tol and 'CHECK' not in s else 'WRONG'
    for c in (2,3):
        b,l=j(D['B'][k][c]),j(D['L'][k][c]); T[kind,bn,b+' -> '+l]+=1
        if b=='right' and l!='right': print('!!',k,b,l,want,D['B'][k][c],D['L'][k][c])
        if l=='WRONG' and b!='WRONG' : print('??',k,b,l,want,D['L'][k][c])
for x in sorted(T.items()): print(*x[0],x[1])
