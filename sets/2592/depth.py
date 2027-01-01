# each tiny box's true depth in and out of its solid, and how the kernels' intersections fare by it
import math,sys,glob,re,collections
M=(1<<64)-1
def layout(seed):
    st=[(seed*6151+11)&M]
    def u():
        st[0]=(st[0]*6364136223846793005+1442695040888963407)&M; return (st[0]>>11)/2**53
    ten=lambda x: math.exp(x*math.log(10))
    r=ten(-3+2*u()); hh=r*ten(-1.5+3.5*u()); w=ten(-7.3+2.8*u())
    s0=w*ten(u()-.5); s1=w*ten(u()-.5); a=w*(1+u()); q=u(); s2=a*ten(1.5*q*u()); s=[s0,s1,s2]
    under=s2*(.05+.9*u()); half=math.atan2(r,hh)
    turn=0. if u()<.4 else 6.28*u(); lean=0. if u()<.5 else half*(2.4*u()-1.2)
    if u()<.4: dx=dy=0.
    else:
        dx=-s0*u(); dy=0. if u()<.5 else -s1*u()
    k=seed//6%5
    if k<2: n=(.6,0.,.8); at=mul(n,r)
    elif k==2: n=(.8,.6,0.); at=mul(n,r)
    else:
        e=(.8,.6,0.); n=(.48,.36,.8) if k==3 else (-.64,-.48,.6); at=add(mul(e,r),mul(n,.3*r))
    tilt=0. if u()<.4 else 1.5*u()
    z=unit(n); x=unit(cross(n,(.36,-.48,.8))); d=dot(x,z); x=unit(tuple(p-d*q for p,q in zip(x,z))); y=cross(z,x)
    c,sn=math.cos(tilt),math.sin(tilt); C,S=math.cos(turn),math.sin(turn)
    def place(p):
        px,py,pz=p[0]+dx,p[1]+dy,p[2]-under
        px,py=C*px-S*py,S*px+C*py
        py,pz=c*py-sn*pz,sn*py+c*pz
        return tuple(at[i]+x[i]*px+y[i]*py+z[i]*pz for i in range(3))
    return r,s,under,k,place
mul=lambda v,f: tuple(f*q for q in v)
add=lambda a,b: tuple(p+q for p,q in zip(a,b))
dot=lambda a,b: sum(p*q for p,q in zip(a,b))
unit=lambda v: mul(v,1/math.sqrt(dot(v,v)))
cross=lambda a,b: (a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0])
def depth(seed):
    r,s,under,k,place=layout(seed); i=o=0.; n=0
    for a in range(5):
        for b in range(5):
            for c in range(17):
                p=place((s[0]*a/4,s[1]*b/4,s[2]*c/16))
                d=r-math.sqrt(dot(p,p)) if k<2 else r-math.hypot(p[0],p[1]) if k==2 else .3*r-math.hypot(math.hypot(p[0],p[1])-r,p[2])
                i=max(i,d); o=max(o,-d); n+=d>0
    return i,o,s,n/425
if __name__=='__main__':
    src=open('/home/stonelyd/s2344-keep/2522/left.py').read().split("for name,lo in")[0]; exec(src)
    rows=[]; worst=0
    for k in B:
        if k not in N: continue
        i,o,s,f=depth(int(re.match(r'T(\d+)',k)[1])); worst=max(worst,abs(f-B[k][1][5])); rows.append((k,i,o,s,cls(B[k][0]['I'],B[k][1][5]),cls(N[k][0]['I'],N[k][1][5])))
    print('boxes',len(rows),'| greatest gap between my share inside and the harness\'s:',round(worst,3))
    import os
    if os.environ.get('ROWS'):
        with open(os.environ['ROWS'],'w') as f:
            f.write('row\tin_nm\tout_nm\tbox_um\tcommon_share\tmain_I\tb2522_I\tmain_U\tb2522_U\tmain_S\tb2522_S\n')
            for x in sorted(rows,key=lambda x:-min(x[1],x[2])):
                if 1e-7<=min(x[1],x[2])<1e-6: f.write('\t'.join([x[0],'%.0f'%(x[1]*1e9),'%.0f'%(x[2]*1e9),' x '.join('%.2f'%(y*1e6) for y in x[3]),'%.4f'%B[x[0]][1][5],x[4],x[5]]+[R[x[0]][0][o][:22] for o in 'US' for R in (B,N)])+'\n')
    bands=[('over 2 um',2e-6,9),('1 to 2 um',1e-6,2e-6),('0.5 to 1 um',5e-7,1e-6),('0.1 to 0.5 um',1e-7,5e-7),('10 to 100 nm',1e-8,1e-7),('under 10 nm, not none',1e-12,1e-8)]
    print('in and out by at least | boxes | main right wrong refused | branch right wrong refused | widest side of the wrong ones on the branch')
    for n,lo,hi in bands:
        q=[x for x in rows if lo<=min(x[1],x[2])<hi]; c=[collections.Counter(x[j] for x in q) for j in (4,5)]
        ws=sorted(sorted(x[3])[1] for x in q if x[5]=='wrong'); big=max((max(x[3]) for x in q if x[5]=='wrong'),default=0)
        print(f"{n:22} {len(q):5} | {c[0]['right']:5} {c[0]['wrong']:5} {c[0]['refused']:5} | {c[1]['right']:5} {c[1]['wrong']:5} {c[1]['refused']:5} | longest {big*1e6:.1f} um")
    print('left over 1 um:')
    for x in sorted(rows,key=lambda x:-min(x[1],x[2])):
        if min(x[1],x[2])>1e-6 and x[5]=='wrong': print('  ',x[0],'in %.2f out %.2f um'%(x[1]*1e6,x[2]*1e6),['%.2f'%(y*1e6) for y in x[3]],N[x[0]][0]['I'][:20],'U',N[x[0]][0]['U'][:8],'S',N[x[0]][0]['S'][:8])
