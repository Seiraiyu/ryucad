# known2.py <ryucad>: #2641 (a hole's wall within 10 nm of a cone's tip) and #2567's first layout, through every command
import json,math,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
X=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(prefix='k2.',dir='/home/stonelyd/rel13p7/tmp'); E=dict(os.environ,RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1')
def run(d,*a):
    p=subprocess.run([X,*a],capture_output=True,text=True,env=dict(E,RYUCAD_CACHE_DIR=d+'/c'),cwd=d); t=(p.stdout.strip() or p.stderr.strip()).splitlines()
    return json.loads(t[-1])
def codes(o,k=None):
    s=set()
    def w(v):
        if isinstance(v,dict):
            if isinstance(v.get('code'),str): s.add(v['code'])
            [w(x) for x in v.values()]
        elif isinstance(v,list): [w(x) for x in v]
    w(o); return sorted(s)
def case(name,right,feats,tools,op,extra=False):
    d=tempfile.mkdtemp(dir=W); run(d,'init','--no-agents-md'); run(d,'part','create','p')
    for f in feats:
        o=run(d,'feature','add','p',*f); assert o['ok'],o
    b=run(d,'feature','add','p','boolean','--op',op,'--target',feats[0][2],*[x for t in tools for x in('--tool',t)])
    r=run(d,'rebuild','p'); c=run(d,'check','p'); v=None; m=run(d,'mass','p')
    if m['ok']: v=m['result']['volume']['m3']*1e9
    s=f"{name} {op}: rebuild {'ok' if r['ok'] else 'FAILS'} {codes(r)} {[w if isinstance(w,str) else w.get('code') for w in r.get('warnings',[])]}; mass {v if v is None else round(v,4)} {codes(m)[:3]}"+(f" (right {right:.4g})" if right is not None else '')+f"; check {'ok' if c['ok'] else 'FAILS'} {codes(c)}"
    if extra:
        t=run(d,'export','p','--out','a.stl'); g=run(d,'render','p','--out','a.png'); s+=f"; stl {'ok' if t['ok'] else codes(t)}; render {'ok' if g['ok'] else 'FAILS'} {len(g['warnings'])} warnings"
    return s
def overlap(r,a,off):
    import numpy as np
    n,m,k=500,100,240; H=60.; h=(np.arange(n)+.5)/n*H; q=(np.arange(m)+.5)/m; t=(np.arange(k)+.5)/k*2*math.pi; tot=0.
    for z in h:
        R=z/3; x=R*q[:,None]*np.cos(t); y=R*q[:,None]*np.sin(t); dx=x-(r+off); u=y*math.cos(a)+z*math.sin(a)  # distance to the axis through (r+off,0,tip) along (0,sin,cos)
        tot+=((dx*dx+u*u<r*r)*q[:,None]).sum()*R*R/m*2*math.pi/k*H/n
    return tot
J=[]; V=math.pi*400*20
def hole(r,deg,off,op,ex=False):
    a=math.radians(deg); L=100.; o=(r+off,-L*math.sin(a),60-L*math.cos(a))
    f=[['cone','--id','c','--param','radius=20mm','--param','height=60mm'],['cylinder','--id','h','--param',f'radius={r}mm','--param','height=200mm','--origin='+','.join(f'{v!r}mm' for v in o),f'--z=0,{math.sin(a)!r},{math.cos(a)!r}','--x=1,0,0']]
    w=overlap(r,a,off); right={'subtract':V-w,'intersect':w,'unite':V+math.pi*r*r*200-w}[op]
    return (f"#2641 hole r{r} leaning {deg}, moved {off:+g} mm",right,f,['h'],op,ex)
for op in('subtract','intersect','unite'): J.append(hole(10,45,5e-6,op,True))
for r,ds in((5,(25,30,45,75)),(10,(30,45,60,75)),(30,(45,60,75))):
    for g in ds:
        if (r,g)!=(10,45): J.append(hole(r,g,5e-6,'subtract'))
        for off in(.001,-.001,.01,-.01,.1,-.1): J.append(hole(r,g,off,'subtract'))
F=[['torus','--id','t','--param','major_radius=20mm','--param','minor_radius=5mm'],['cylinder','--id','plug','--param','radius=35mm','--param','height=10mm','--origin=-6.25mm,-18.75mm,-5mm'],['sphere','--id','ball','--param','radius=20mm','--origin=-6.25mm,-6.25mm,0mm']]
for op,right in(('intersect',6800.),('subtract',3054.),('unite',62744.)): J.append(("#2567 torus, plug, ball",right,F,['plug','ball'],op,True))
for dz in(.001,-.001,.01,-.01,.1,-.1):
    G=[F[0],F[1][:-1]+[f'--origin=-6.25mm,-18.75mm,{-5+dz}mm'],F[2]]; J.append((f"#2567 plug moved {dz:+g} mm along its axis",None,G,['plug','ball'],'intersect'))
with ThreadPoolExecutor(3) as p:
    for s in p.map(lambda j:case(*j),J): print(s,flush=True)
