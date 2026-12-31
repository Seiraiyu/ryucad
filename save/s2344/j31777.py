from decimal import Decimal as D, getcontext
import numpy as np
getcontext().prec=40
R=.0125;r=R/4
def f(x,y,z,m=np):  # signed gaps (>0 outside): target torus, tool1 cyl, tool2 cyl wall / cap, tool3 torus
    if m is not np: return f([float(x)][0],float(y),float(z))
    h=m.sqrt(x*x+y*y); t=m.sqrt((h-R)**2+z*z)-r
    a=m.sqrt((x+.0078125)**2+(y+.015625)**2)-.021875
    b=m.sqrt((x-.00234375)**2+(z-.0015625)**2)-.0171875
    c=.00234375-y
    h3=m.sqrt((x+.00625)**2+(y+.01171875)**2); d=m.sqrt((h3-.0046875)**2+(z-.003125)**2)-.0046875/4
    return t,a,abs(z)-.008125,b,c,d
class M: sqrt=staticmethod(lambda v: v.sqrt())
p=[D(v) for v in ('-0.014737725040494407','0.005128575149130475','-0.00035668870741197565')]
print('gaps at the point (m):',[f'{float(v):.3e}' for v in f(*p,M)])
# region of the torus surface outside all tools near there: param u around z axis, v about tube
def surf(u,v): h=R+r*np.cos(v); return h*np.cos(u),h*np.sin(u),r*np.sin(v)
import math
u0=math.atan2(float(p[1]),float(p[0])); v0=math.atan2(float(p[2]),math.hypot(float(p[0]),float(p[1]))-R)
n=3001; U,V=np.meshgrid(u0+np.linspace(-.02,.02,n),v0+np.linspace(-.25,.25,n)); x,y,z=surf(U,V)
def out(x,y,z): t,a,az,b,c,d=f(x,y,z); return (np.maximum(a,az)>0)&(np.maximum(b,c)>0)&(d>0),a,b
m,a,b=out(x,y,z); A=m*(R+r*np.cos(V))*r*(.04/(n-1))*(.5/(n-1))
print('outside all tools on the surface: cells',m.sum(),'area m2',A.sum(),'largest of min(gap1,gap2) m',np.where(m,np.minimum(a,b),0).max(),'touches window edge',m[0].any()|m[-1].any()|m[:,0].any()|m[:,-1].any())
if m.any(): print('extent',np.ptp(x[m]),np.ptp(y[m]),np.ptp(z[m]))
# volume of the lost piece below the surface
vol=0;q=600;dep=0
for s in np.linspace(0,4e-5,401):
    rr=r-s;UU,VV=np.meshgrid(u0+np.linspace(-.02,.02,q),v0+np.linspace(-.25,.25,q));h=R+rr*np.cos(VV);X,Y,Z=h*np.cos(UU),h*np.sin(UU),rr*np.sin(VV);k,_,_=out(X,Y,Z)
    if k.any(): dep=s
    vol+=(k*h*rr).sum()*(.04/(q-1))*(.5/(q-1))*1e-7
print('lost volume m3',vol,'depth reached',dep,'of subtract',vol/2.3722e-7)
