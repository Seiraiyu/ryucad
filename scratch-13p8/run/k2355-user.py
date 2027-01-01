# k2355-user.py <new> <old>: the lost leaning hole: what a user sees, the older version, ways round it, and round-number layouts at 24 turns
import json,math,sys,os,subprocess,tempfile
from concurrent.futures import ThreadPoolExecutor
N,O=map(os.path.realpath,sys.argv[1:3]); W=tempfile.mkdtemp(prefix='k2355u.',dir='/home/stonelyd/rel13p7/tmp')
def cr(a,b): return [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]
def un(v): n=math.sqrt(sum(q*q for q in v)); return [q/n for q in v]
def turn(z,x,deg):
    y=cr(z,x); a=math.radians(deg); return [math.cos(a)*x[q]+math.sin(a)*y[q] for q in range(3)] if deg else x
def go(j):
    n,X,R,H,z0,mid,z,x,r,L,op,raw=j; d=tempfile.mkdtemp(dir=W); e=dict(os.environ,RYUCAD_NO_DAEMON='1',RAYON_NUM_THREADS='1',RYUCAD_CACHE_DIR=d+'/c')
    def run(*a):
        p=subprocess.run([X,*a],capture_output=True,text=True,env=e,cwd=d); return json.loads((p.stdout.strip() or p.stderr.strip()).splitlines()[-1])
    f=lambda v:','.join(repr(q) for q in v); mm=lambda v:','.join(f'{q!r}mm' for q in v)
    run('init','--no-agents-md'); run('part','create','p'); run('feature','add','p','cone','--id','c','--param',f'radius={R}mm','--param',f'height={H}mm',f'--origin=0mm,0mm,{z0}mm')
    q=run('feature','add','p','cylinder','--id','h','--param',f'radius={r}mm','--param',f'height={L}mm','--origin='+mm([mid[i]-z[i]*L/2 for i in range(3)]),'--z='+f(z),*(['--x='+f(x)] if x else []),'--operation',op,'--target','c')
    rb,c,m=run('rebuild','p'),run('check','p'),run('mass','p'); V=math.pi*R*R*H/3; g=m['result']['volume']['m3']*1e9 if m['ok'] else None
    s='error' if not(q['ok'] and rb['ok']) else 'LOST' if g is not None and op=='cut' and abs(g-V)<1e-3 else 'cut'
    if raw:
        t=run('export','p','--out','a.stl'); return n,s,json.dumps({'add':q.get('warnings') if q['ok'] else q['error']['code'],'rebuild':rb.get('warnings') if rb['ok'] else rb['error']['message'][:200],'check':c.get('warnings') if c['ok'] else c['error']['code'],'stl':[t['ok'],t['warnings']],'volume':g})
    return n,s,g
b=51.096800203035767; z=[0.7745661839611685,0.25514226217125574,-0.5787483500779657]; x0=[-0.6324928668877091,0.31245343421761507,-0.7087493384700865]; S=(3*b,2.25*b,-1.5*b); r=1.2068676585803445
J=[(f'{v} {op}',X,*S,[b,0,0],z,turn(z,x0,15),r,6*b,op,1) for v,X in(('new',N),('old',O)) for op in('cut','intersect','join')]
J+=[(f'moved {dx} mm along x',N,*S,[b+dx,0,0],z,turn(z,x0,15),r,6*b,'cut',0) for dx in(.001,.01,.1,1,-.001,-.01,-.1,-1)]
for R,H in((50,40),(60,45),(75,60),(30,60)):
    for lean in(40,60):
        for az in(10,20,35):
            a,c=math.radians(lean),math.radians(az); w=un([math.sin(a)*math.cos(c),math.sin(a)*math.sin(c),-math.cos(a)]); u=un(cr(w,[0.,0.,1.]))
            J+=[(f'round cone r{R} h{H}, 2.4 mm hole, lean {lean}, aside {az}',N,R,H,0,[R/3,0,H/2],w,None if t<0 else turn(w,u,15*t),1.2,6*R,'cut',0) for t in range(-1,24)]
with ThreadPoolExecutor(8) as p: Q=list(p.map(go,J))
for q in Q[:14]: print(*q)
c={}
for n,s,g in Q[14:]: c.setdefault(n,{}).setdefault(s,0); c[n][s]+=1
for n,k in c.items(): print(n,k) if set(k)!={'cut'} else None
print(len(c),'round layouts,',len(Q)-14,'cuts:',{s:sum(k.get(s,0) for k in c.values()) for s in('cut','LOST','error')},'default turn:',[Q[14+25*i][1] for i in range(len(c))])
