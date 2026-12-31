exec(open('/tmp/rv2500/s1009.py').read().split('es=[')[0])
es=[0]*10
def tiny(s):
    q=R(s*104729+3); q.k(4); q.k(10); q.k(2)
    if q.k(3)!=0: q.u(0,6.28)
    q.l(1e-2,.9); q.l(1e-2,1.2); q.k(4); q.k(2)
    # array literal evaluates q.u inside before the index
    q.u(.05,.95); q.k(5)
    k=q.l(.3,30.0); r=.01; h=.01/q.l(.01,.3); sz=[q.l(1e-7,3e-6)*k,q.l(1e-7,3e-6)*k,q.l(3e-7,1e-5)*k]
    dx=-q.u(0,1.2)*sz[2]*r/h; tu=q.u(0,6.28); dz=-sz[2]*q.u(.3,.99)
    return r,h,sz,dx,tu,dz
r,h,sz,dx,tu,dz=tiny(5); print('r',r,'h',h,'size',sz,'dx',dx,'turn',tu,'dz',dz,'rad nm',-dz*r/h*1e9)
k=r/h; R0=-dz*k; ct,st=cos(tu),sin(tu); best=(0,);V=0;N=80
for i in range(N):
  for j in range(N):
    u,v=sz[0]*(i+.5)/N,sz[1]*(j+.5)/N; x=dx+u*ct-v*st; y=u*st+v*ct; rho=hypot(x,y)
    if rho<R0:
        V+=(R0-rho)/k; z=(R0-rho)/(k+sqrt(1+k*k)); t=min(u,v,sz[0]-u,sz[1]-v,z,sz[2]-z); best=max(best,(t,u,v))
print('share',V*sz[0]*sz[1]/N/N/(sz[0]*sz[1]*sz[2]),'deepest nm',best[0]*1e9)
