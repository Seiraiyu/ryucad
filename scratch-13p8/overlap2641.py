import math,re,numpy as np
from concurrent.futures import ProcessPoolExecutor
V=math.pi*400*20
def ov(j):
    r,g,off,mass=j; a=math.radians(g); s,c=math.sin(a),math.cos(a); t=0.; n,m,k=1500,120,360
    # depth below the tip, graded to it
    e=((np.arange(n+1))/n)**2*60; q=(np.arange(m)+.5)/m; th=(np.arange(k)+.5)/k*2*math.pi; C,S=np.cos(th),np.sin(th)
    for i in range(n):
        z=(e[i]+e[i+1])/2; R=z/3; x=R*q[:,None]*C-(r+off); u=R*q[:,None]*S*c+z*s
        t+=((x*x+u*u<r*r)*q[:,None]).sum()*R*R/m*2*math.pi/k*(e[i+1]-e[i])
    return j,t,V-mass
if __name__=='__main__':
    J=[]
    for l in open('out137/known2.txt'):
        m=re.search(r'hole r(\d+) leaning (\d+), moved (\S+) mm subtract: rebuild ok \[\].*mass ([\d.]+)',l)
        if m: J.append((int(m[1]),int(m[2]),float(m[3]),float(m[4])))
    with ProcessPoolExecutor(5) as p: R=list(p.map(ov,J))
    w=max(R,key=lambda x:abs(x[2]/x[1]-1))
    for x in sorted(R,key=lambda x:-abs(x[2]/x[1]-1))[:4]: print(x)
    print(len(R),'built; cut volume against quadrature, worst',w,f'{(w[2]/w[1]-1)*100:.2f}%')
