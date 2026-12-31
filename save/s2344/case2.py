import math
R,H=0.019594518827919228,.0165
sx,sy,sz=0.018579264333529202,0.0005702785181493903,0.0020166823777047604
c=(-0.013855812338543182,-0.013855812338543176); X=(0.6753778330920894,0.7374718859508027); Y=(-0.7374718859508027,0.6753778330920894)
V=sx*sy*sz; print('whole box',V,'cyl',math.pi*R*R*H)
N=200000; A=0; mx=0; mn=9
far=[math.hypot(c[0]+a*sx*X[0]+b*sy*Y[0],c[1]+a*sx*X[1]+b*sy*Y[1])-R for a in(0,1) for b in(0,1)]
print('corners off the side, um',[round(d*1e6,3) for d in far])
# length along X from the x=0 face until the cylinder is entered, for each y (exact chord)
for i in range(N):
    y=(i+.5)/N*sy; p=(c[0]+y*Y[0],c[1]+y*Y[1]); b=p[0]*X[0]+p[1]*X[1]; q=p[0]**2+p[1]**2-R*R
    d=math.sqrt(b*b-q); t0,t1=-b-d,-b+d
    lo,hi=max(0,t0),min(sx,t1); A+=max(0,hi-lo)*sy/N; mx=max(mx,t0)
I=A*sz; print('exact intersect',I,'outside',V-I,'deepest sliver um',mx*1e6); print('exact unite',math.pi*R*R*H+V-I)
print('main intersect 2.136746638e-8, unite 1.990228877e-5')
