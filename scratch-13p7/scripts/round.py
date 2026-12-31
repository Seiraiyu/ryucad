# round.py <ryucad>: #2504 on a sphere, a cylinder and a torus, with moves off the surface
import json,math,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
X=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(prefix='round.',dir='/home/stonelyd/rel13p7/tmp'); E=dict(os.environ,RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1')
dot=lambda a,b:sum(p*q for p,q in zip(a,b)); cr=lambda a,b:(a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0])
L=lambda *t:tuple(sum(k*v[i] for k,v in t) for i in range(3))
def graze(S,p,n,t,phi,off):
    u=cr(n,t); x=L((math.cos(phi),n),(math.sin(phi),u)); z=L((math.sin(phi),n),(-math.cos(phi),u))
    c=L((1,p),(off,n),(-S[0],x),(-S[2],z))
    if dot(cr(z,x),t)<0: c=L((1,c),(S[1],t))
    return c,x,z
r=.05; slim=(.0009,.011,.0065); c,s=math.cos(.3),math.sin(.3); out=(c,s,0.);rnd=(-s,c,0.);up=(0.,0.,1.)
Vs=4/3*math.pi*r**3; Vc=math.pi*r*r*.2; Vt=2*math.pi**2*r*.015**2
ball=(['sphere',f'radius={r}m'],[],Vs,lambda p:r-math.sqrt(dot(p,p)))
rod=(['cylinder',f'radius={r}m','height=0.2m'],['--origin=0m,0m,-0.1m'],Vc,lambda p:min(r-math.hypot(p[0],p[1]),.1-abs(p[2])))
ring=(['torus',f'major_radius={r}m','minor_radius=0.015m'],[],Vt,lambda p:.015-math.hypot(math.hypot(p[0],p[1])-r,p[2]))
J=[]
for mm in (0,.0001,-.0001,.001,-.001,.01,-.01):
    d=mm/1000; S=(.001,.011,.006); o=(.0115,0.,-.0484123); m=math.sqrt(dot(o,o))
    J.append(('sphere, issue repro',mm,ball,S,(L((1+d/m,o)),(1.,0.,0.),up)))
    for nm in (7,13,20):
        J.append((f'cylinder {nm} nm',mm,rod,slim,graze(slim,L((r,out)),out,rnd,.3,nm*1e-9+d)))
        n=L((math.cos(.4),out),(math.sin(.4),up)); p=L((r,out),(.015,n))
        J.append((f'torus {nm} nm',mm,ring,slim,graze(slim,p,n,cr(n,rnd),.3,nm*1e-9+d)))
def overlap(f,S,pl,N=(24,60,40)):
    o,x,z=pl; y=cr(z,x); k=0
    for a in range(N[0]):
        for b in range(N[1]):
            for e in range(N[2]): k+=f(L((1,o),((a+.5)/N[0]*S[0],x),((b+.5)/N[1]*S[1],y),((e+.5)/N[2]*S[2],z)))>0
    return k/N[0]/N[1]/N[2]*S[0]*S[1]*S[2]
def go(j):
    i,(tag,mm,(prim,pl0,V,f),S,pl)=j; d=f'{W}/{i}'; os.mkdir(d); env=dict(E,RYUCAD_CACHE_DIR=d+'/c'); B=S[0]*S[1]*S[2]; res=[]
    def ry(*a):
        p=subprocess.run([X,*a],cwd=d,env=env,capture_output=True,text=True); return json.loads(p.stdout)
    ry('init','--no-agents-md'); I=overlap(f,S,pl)
    for op,want in (('cut',V-I),('join',V+B-I),('intersect',I)):
        assert ry('part','create',op)['ok']; q=ry('feature','add',op,prim[0],'--id','a',*['--param='+v for v in prim[1:]],*pl0); assert q['ok'],q
        q=ry('feature','add',op,'box','--id','b',*[f'--param={k}={v!r}m' for k,v in zip('xyz',S)],'--origin='+','.join(f'{v!r}m' for v in pl[0]),'--x='+','.join(map(repr,pl[1])),'--z='+','.join(map(repr,pl[2])),'--operation',op,'--target','a'); assert q['ok'],q
        b=ry('rebuild',op)
        if not b['ok']: res.append(op+' refused:'+','.join(x['error']['code'] for p in b['error']['details']['parts'] for x in p['features'] if 'error' in x)); continue
        m=ry('mass',op); got=m['result']['volume']['m3'] if m['ok'] else None
        res.append(op+(' mass fails' if got is None else ' right' if abs(got-want)<.012*B else f' WRONG {(got-want)*1e9:+.2f} mm3 of box {B*1e9:.1f}')+(' +warning' if b['warnings'] else ' silent' if got is None or abs(got-want)>=.012*B else ''))
    return f'{mm:+.4f} mm {tag}: '+'; '.join(res)
with ThreadPoolExecutor(6) as P:
    for l in P.map(go,enumerate(J)): print(l,flush=True)
