import re,sys
from math import *
i0=int(sys.argv[1])
G=[(-.9602898564975363,.1012285362903763),(-.7966664774136267,.2223810344533745),(-.525532409916329,.3137066458778873),(-.1834346424956498,.362683783378362)]; G+=[(-x,w) for x,w in G]
V={}
for l in open('/tmp/s2344/x13.txt'):
    m=re.match(r'W (\d+)([SIU]) .*masses \[([^,]*),',l)
    if m: V[int(m[1]),m[2]]=float(m[3])
for l in open('/tmp/s2344/z13.txt'):
    i=int(l.split()[1])
    if i!=i0: continue
    r,h=map(float,l.split()[2:4]); box=eval(re.search(r'\[.*?\]',l)[0])
    m=re.search(r'p Rigid \{ rot: (\[\[.*?\]\]), trans: Vector3 \{ x: (\S+), y: (\S+), z: (\S+) \} \}',l); R=eval(m[1]); T=[float(m[k]) for k in(2,3,4)]
    t0=atan2(R[1][0],R[0][0]) if abs(R[2][0])<1e-12 else atan2(R[1][1],R[0][1]); lean=abs(R[2][2]-1)>1e-12; top=1.0 if lean else min(1.0,-T[2]/h)
    def run(nz,nt):
        cs=[(cos(t0+(j+.5)*2*pi/nt),sin(t0+(j+.5)*2*pi/nt)) for j in range(nt)]; tot=0
        A=[[R[0][k]*c+R[1][k]*s for k in range(3)] for c,s in cs]
        for n in range(nz):
            for x,w in G:
                s=top*(n+(x+1)/2)/nz; z=-h*s; rho=r*s
                B=[-R[0][k]*T[0]-R[1][k]*T[1]+R[2][k]*(z-T[2]) for k in range(3)]; sm=0
                for a in A:
                    lo,hi=0.,rho
                    for k in range(3):
                        for p,q in((a[k],B[k]),(-a[k],box[k]-B[k])):
                            if p>0: lo=max(lo,-q/p)
                            elif p<0: hi=min(hi,-q/p)
                            elif q<0: hi=-1
                    if hi>lo: sm+=hi*hi-lo*lo
                tot+=sm*pi/nt*w/2/nz
        return tot*h*top
    a,b=run(40,4000),run(90,8000)
    print(i,f"formula {b:.7e} (finer step moved it {abs(a-b)/b:.0e}) body {V[i,'I']:.7e} off {(V[i,'I']-b)/b:+.1e}")
