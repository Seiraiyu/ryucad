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
    rb,m=run('rebuild','p'),run('mass','p'); V=math.pi*R*R*H/3; g=m['result']['volume']['m3']*1e9 if m['ok'] else None
    s='error' if not(q['ok'] and rb['ok']) else 'LOST' if g is not None and op=='cut' and abs(g-V)<1e-3 else 'cut'
    if raw:
        t=run('export','p','--out','a.stl'); return n,s,json.dumps({'add':q.get('warnings') if q['ok'] else q['error']['code'],'rebuild':rb.get('warnings') if rb['ok'] else rb['error']['message'][:200],'check':c.get('warnings') if c['ok'] else c['error']['code'],'stl':[t['ok'],t['warnings']],'volume':g})
    return n,s,g
J=[]
for R,H in((40,30),(50,50),(30,60)):
    s=math.degrees(math.atan2(R,H))                    # the side's angle from straight down
    for d in(1,3,8):
        for az in(5,15,30):
            a,c=math.radians(s+d),math.radians(az); w=un([math.sin(a)*math.cos(c),math.sin(a)*math.sin(c),-math.cos(a)]); u=un(cr(w,[0.,0.,1.]))
            J+=[(f'cone r{R} h{H}, 2 mm hole {d} deg off the side, {az} aside, turn',N,R,H,0,[R/3,0,H/2],w,None if t<0 else turn(w,u,30*t),1.0,6*max(R,H),'cut',0) for t in range(-1,12)]
with ThreadPoolExecutor(8) as p: Q=list(p.map(go,J))
c={}
for k,(n,s,g) in enumerate(Q): c.setdefault(n,[]).append((k%13,s))
for n,v in c.items():
    b=[(('default' if k==0 else 30*(k-1)),s) for k,s in v if s!='cut']
    if b: print(n,b)
print(len(c),'layouts,',len(Q),'cuts:',{s:sum(q[1]==s for q in Q) for s in('cut','LOST','error')})
