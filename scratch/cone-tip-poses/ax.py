import math
def pose(seed):
    st=[(seed*7919+77)&(2**64-1)]
    def u():
        st[0]=(st[0]*6364136223846793005+1442695040888963407)&(2**64-1); return (st[0]>>11)/2**53
    ten=lambda x:10**x
    r=ten(-3+2*u()); ratio=ten(-1+2.7*u()); s=[ten(-5+4.5*u()) for _ in range(3)]; under=s[2]*(1.3*u()-.15)
    turn=math.floor(4*u())*math.pi/2 if u()<.4 else 6.3*u()
    half=math.atan2(1,ratio); c=int(8*u())
    lean=0.0 if c==0 else 1e-6*(u()-.5) if c==1 else 1.2*u() if c==2 else half if c==3 else half*(2.8*u()-1.4)
    ax='X' if u()<.5 else 'Y'; return r,ratio,s,under,turn,lean/half,ax

