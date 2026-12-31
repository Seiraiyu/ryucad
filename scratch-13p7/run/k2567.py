# k2567.py <ryucad>: #2567's first layout built several ways
import json,os,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
X=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(prefix='k3.',dir='/home/stonelyd/rel13p7/tmp')
T=['torus','--id','t','--param','major_radius=20mm','--param','minor_radius=5mm']
def P(dz=0,dx=0,op=None): return ['cylinder','--id','plug','--param','radius=35mm','--param','height=10mm',f'--origin={-6.25+dx}mm,-18.75mm,{-5+dz}mm']+(['--operation',op,'--target','t'] if op else [])
def S(x,op=None): return ['sphere','--id','ball','--param','radius=20mm','--origin=-6.25mm,-6.25mm,0mm']+(['--x=0.8660254037844387,0.5,0'] if x else [])+(['--operation',op,'--target','t'] if op else [])
def B(op,*tools,id='b'): return ['boolean','--id',id,'--op',op,'--target','t']+[y for q in tools for y in('--tool',q)]
J=[]
for x in(0,1):
    J+=[(f'turn{30*x} plug,ball in one',[T,P(),S(x),B('intersect','plug','ball')]),(f'turn{30*x} ball,plug in one',[T,P(),S(x),B('intersect','ball','plug')]),
     (f'turn{30*x} plug then ball',[T,P(),S(x),B('intersect','plug'),B('intersect','ball',id='b2')]),(f'turn{30*x} ball then plug',[T,P(),S(x),B('intersect','ball'),B('intersect','plug',id='b2')]),
     (f'turn{30*x} --operation plug then ball',[T,P(op='intersect'),S(x,op='intersect')]),(f'turn{30*x} --operation ball then plug',[T,S(x,op='intersect'),P(op='intersect')]),
     (f'turn{30*x} plug+ball united? cut',[T,P(),S(x),B('subtract','plug','ball')])]
J+=[('plug alone',[T,P(),B('intersect','plug')]),('ball alone',[T,S(1),B('intersect','ball')])]
for d in(.001,-.001,.01,-.01,.1,-.1): J.append((f'plug then ball, plug moved {d:+g} in z',[T,P(d,op='intersect'),S(1,op='intersect')]))
def go(j):
    n,fs=j; d=tempfile.mkdtemp(dir=W); E=dict(os.environ,RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1',RYUCAD_CACHE_DIR=d+'/c')
    def run(*a):
        p=subprocess.run([X,*a],capture_output=True,text=True,env=E,cwd=d); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
    def cs(o,s):
        if isinstance(o,dict):
            if isinstance(o.get('code'),str): s.add(o['code'])
            [cs(v,s) for v in o.values()]
        elif isinstance(o,list): [cs(v,s) for v in o]
        return s
    run('init','--no-agents-md'); run('part','create','p'); bad=[f[0]+':'+o['error']['code']+' '+o['error']['message'][:120] for f in fs for o in[run('feature','add','p',*f)] if not o['ok']]
    r,c,m,t,g=run('rebuild','p'),run('check','p'),run('mass','p'),run('export','p','--out','a.stl'),run('render','p','--out','a.png')
    f=lambda o:'ok' if o['ok'] else 'FAILS'
    return f"{n}: {bad} rebuild {f(r)} {sorted(cs(r,set()))}; mass {round(m['result']['volume']['m3']*1e9,3) if m['ok'] else 'FAILS'}; check {f(c)} {sorted(cs(c,set()))}; stl {f(t)}; render {f(g)} {len(g['warnings'])} warnings"
with ThreadPoolExecutor(6) as p:
    for s in p.map(go,J): print(s,flush=True)
