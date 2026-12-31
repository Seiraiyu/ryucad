import re,ast,math
L=open('/tmp/rv2504/w13/four.txt').read().split('\n')
def gl(n):
    xs=[];ws=[]
    for i in range(n):
        x=math.cos(math.pi*(i+.75)/(n+.5))
        for _ in range(60):
            p0,p1=1.0,x
            for k in range(2,n+1): p0,p1=p1,((2*k-1)*x*p1-(k-1)*p0)/k
            d=n*(x*p1-p0)/(x*x-1); dx=p1/d; x-=dx
            if abs(dx)<1e-16: break
        xs.append(x); ws.append(2/((1-x*x)*d*d))
    return xs,ws
X,W=gl(24)
G6=gl(6)
def integ(f,a,b,cuts):
    c=sorted({a,b,*[t for t in cuts if a<t<b]}); s=0
    for u,v in zip(c,c[1:]):
        N=12
        for j in range(N):   # graded to both ends
            g=lambda t:u+(v-u)*(0.5-0.5*math.cos(math.pi*t))
            lo,hi=g(j/N),g((j+1)/N); m,h=(lo+hi)/2,(hi-lo)/2
            s+=h*sum(w*f(m+h*x) for x,w in zip(X,W))
    return s
def rect_disc(R,O,ex,ey,w,h):
    # area of rectangle O+s ex+t ey, 0<=s<=w, 0<=t<=h, within the disc R at the origin
    if R<=0: return 0
    a=O[0]*ex[0]+O[1]*ex[1]; b=O[0]*ey[0]+O[1]*ey[1]
    def f(s):
        q=R*R-(a+s)**2
        if q<=0: return 0
        q=math.sqrt(q); return max(0,min(h,q-b)-max(0,-q-b))
    cuts=[-a-R,-a+R]
    for t in (0,h):
        q=R*R-(b+t)**2
        if q>0: q=math.sqrt(q); cuts+=[-a-q,-a+q]
    return integ(f,0,w,cuts)
for i in range(0,len(L)-1,2):
    m=re.match(r'POSE (\w+) (\d+) \w+\((.*?)\) w (\[.*?\]) corner (\[.*?\]) axes (\[\[.*\]\])',L[i]); k=m[1]
    a=list(map(float,m[3].split(','))); w,o,e=(ast.literal_eval(m[j]) for j in (4,5,6)); box=w[0]*w[1]*w[2]
    r=a[0]
    if k=='sphere':
        # nearest point of the box to the centre
        near=sum((t:=min(max(-sum(o[c]*e[j][c] for c in range(3)),0),w[j])+sum(o[c]*e[j][c] for c in range(3)))**2 for j in range(3))**.5
        print(k,m[2],'axes z',e[2],'nearest box point to centre minus r: %.4e'%(near-r),'body %.10e'%(4/3*math.pi*r**3)); print('   ',L[i+1][:230]); continue
    Rz={'cyl':lambda z:r,'cone':lambda z:r*(1-z/a[-1]),'fru':lambda z:r+(a[1]-r)*z/a[2]}[k]; H=a[-1]
    body={'cyl':math.pi*r*r*H,'cone':math.pi*r*r*H/3,'fru':math.pi*H/3*(r*r+r*a[-2]+a[-2]**2)}[k]
    z0,z1=o[2],o[2]+w[2]; n=16; s=0
    if k=='cyl': v=rect_disc(r,o,e[0],e[1],w[0],w[1])*w[2]
    else:
        for j in range(n):
            lo=z0+(z1-z0)*j/n; hi=z0+(z1-z0)*(j+1)/n; mid,h=(lo+hi)/2,(hi-lo)/2
            for x,q in list(zip(X,W))[::1]: s+=0
            for x,q in zip(*G6): s+=h*q*rect_disc(Rz(mid+h*x),o,e[0],e[1],w[0],w[1])
        v=s
    g=dict(re.findall(r'(int|uni|sub) \w+ v([\d.e-]+)',L[i+1]))
    print(k,m[2],'exact int %.9e uni %.9e'%(v,body+box-v),'| whole box %.9e bare body %.9e'%(box,body),'| got',g)
