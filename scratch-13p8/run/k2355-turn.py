# the leaning bore of #2646 (seed 941) at its own turn about its axis and 23 others
import importlib.util,json,math,sys,os,subprocess,tempfile
from concurrent.futures import ThreadPoolExecutor
X=os.path.realpath(sys.argv[1]); W=tempfile.mkdtemp(prefix='k2355t.',dir='/home/stonelyd/rel13p7/tmp')
b=51.096800203035767; z=[0.7745661839611685,0.25514226217125574,-0.5787483500779657]; x0=[-0.6324928668877091,0.31245343421761507,-0.7087493384700865]
y0=[z[1]*x0[2]-z[2]*x0[1],z[2]*x0[0]-z[0]*x0[2],z[0]*x0[1]-z[1]*x0[0]]; L=6*b; r=1.2068676585803445; V=math.pi*(3*b)**2*2.25*b/3; T=math.pi*r*r*L; I=156.4998
def go(j):
    k,op,want=j; a=math.radians(15*k); x=[math.cos(a)*x0[q]+math.sin(a)*y0[q] for q in range(3)] if k else x0; d=tempfile.mkdtemp(dir=W); e=dict(os.environ,RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1',RYUCAD_CACHE_DIR=d+'/c')
    def run(*a):
        p=subprocess.run([X,*a],capture_output=True,text=True,env=e,cwd=d); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
    f=lambda v:','.join(repr(q) for q in v); mm=lambda v:','.join(f'{q!r}mm' for q in v)
    run('init','--no-agents-md'); run('part','create','p')
    run('feature','add','p','cone','--id','c','--param',f'radius={3*b}mm','--param',f'height={2.25*b}mm',f'--origin=0mm,0mm,{-1.5*b}mm')
    q=run('feature','add','p','cylinder','--id','h','--param',f'radius={r}mm','--param',f'height={L}mm','--origin='+mm([[b,0,0][i]-z[i]*L/2 for i in range(3)]),'--z='+f(z),'--x='+f(x),'--operation',op,'--target','c')
    R,c,m=run('rebuild','p'),run('check','p'),run('mass','p'); g=m['result']['volume']['m3']*1e9 if m['ok'] else None
    w=sorted({str(i.get('code')) for i in R.get('warnings',[]) if isinstance(i,dict)})
    return f"turn {15*k:3} {op}: {q['ok']} rebuild {R['ok']} {w} check {c['ok']} volume {g} want {want:.3f} {'RIGHT' if g and R['ok'] and abs(g-want)<1 else 'NOT RIGHT'}"
J=[(k,o,w) for k in range(24) for o,w in(('cut',V-I),('intersect',I),('join',V+T-I))]
with ThreadPoolExecutor(8) as p: R=list(p.map(go,J))
print('\n'.join(R[:3])); print('\n'.join(q for q in R[3:] if q.endswith('NOT RIGHT'))); print(sum(q.endswith(' RIGHT') and not q.endswith('NOT RIGHT') for q in R),'of',len(R),'right')
