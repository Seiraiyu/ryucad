import random,math
random.seed(1); r=0.005; N=4000000
# sphere r, tools: box, cyl r.005 h.0025 at z=.005 (base), cyl r.005 h.004 at (.005,0,0)
ins=[0,0]; c={}
L=2*r
for _ in range(N):
    x,y,z=(random.uniform(-r,r) for _ in range(3))
    if x*x+y*y+z*z>r*r: continue
    b=.001<x<.005 and -.0005<y<.0005 and -.002<z<.002
    c1=x*x+y*y<r*r and .005<z<.0075
    c2=(x-.005)**2+y*y<r*r and 0<z<.004
    ins[b or c1 or c2]+=1
v=L**3/N; print('common %.4e rest %.4e'%(ins[1]*v,ins[0]*v))
