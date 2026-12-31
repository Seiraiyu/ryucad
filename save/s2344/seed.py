import math
def go(seed):
    s=[seed*7919+77]
    def u():
        s[0]=(s[0]*6364136223846793005+1442695040888963407)%2**64
        return (s[0]>>11)/2**53
    ten=lambda x:10**x
    r=ten(-3+2*u()); ratio=ten(-1+2.7*u()); hh=r*ratio
    b=[ten(-5+4.5*u()) for _ in range(3)]; under=b[2]*(1.3*u()-0.15)
    turn=math.floor(4*u())*math.pi/2 if u()<0.4 else 6.3*u()
    half=math.atan2(1,ratio); k=int(8*u())
    lean={0:lambda:0.0,1:lambda:1e-6*(u()-.5),2:lambda:1.2*u(),3:lambda:half}.get(k,lambda:half*(2.8*u()-1.4))()
    ax='X' if u()<.5 else 'Y'
    off=0.0 if u()<.75 else ten(-10+6*u()); slide=0.0 if u()<.5 else -b[1]*u()
    whole=u()<.5
    print(dict(r=r,h=hh,box=b,under=under,turn=turn,lean=lean,half=half,ax=ax,off=off,slide=slide,identity=whole))
go(1841); go(1083)
