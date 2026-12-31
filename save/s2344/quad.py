import math
r,h=6.95e-3,9.25e-4; w,d,l=4.8e-3,2.84e-3,2e-3; a=math.atan2(r,h); c,s=math.cos(a),math.sin(a); k=r/h
# M=Rz(90)Ry(a): Ry(x,y,z)=(cx+sz,y,-sx+cz); Rz90 (x,y,z)->(-y,x,z)
def f(v): X,Y,Z=c*v[0]+s*v[2],v[1],-s*v[0]+c*v[2]; return(-Y,X,Z)
o=[8.7e-7,0,h]; t=f((0,0,-1.3e-3)); o=[o[i]+t[i] for i in range(3)]; dz=f((0,0,1))
def g(n):
    tot=0
    for i in range(n):
        for j in range(n):
            q0=f(((i+.5)/n*w,(j+.5)/n*d,0)); p=[o[m]+q0[m] for m in range(3)]
            q=r-k*p[2]; A=dz[0]**2+dz[1]**2-(k*dz[2])**2; B=2*(p[0]*dz[0]+p[1]*dz[1]+q*k*dz[2]); C=p[0]**2+p[1]**2-q*q
            D=B*B-4*A*C; ts=[0,l,-p[2]/dz[2],(h-p[2])/dz[2]]
            if D>0:
                Q=-(B+math.copysign(math.sqrt(D),B))/2
                if Q: ts.append(C/Q)
                if abs(A)>1e-300: ts.append(Q/A)
            ts=sorted(min(l,max(0,x)) for x in ts)
            for u,v in zip(ts,ts[1:]):
                m=(u+v)/2; P=[p[e]+m*dz[e] for e in range(3)]
                if P[2]>0 and math.hypot(P[0],P[1])<r-k*P[2]: tot+=v-u
    return tot*w*d/n/n
for n in (48,200,800): print(n,g(n))
