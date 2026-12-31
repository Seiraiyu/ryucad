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
    rb=run('rebuild','p'); V=math.pi*R*R*H/3; g=None
    s='error' if not(q['ok'] and rb['ok']) else 'LOST' if 'changes nothing' in str(rb.get('warnings')) else 'cut'
    if raw:
        t=run('export','p','--out','a.stl'); return n,s,json.dumps({'add':q.get('warnings') if q['ok'] else q['error']['code'],'rebuild':rb.get('warnings') if rb['ok'] else rb['error']['message'][:200],'check':c.get('warnings') if c['ok'] else c['error']['code'],'stl':[t['ok'],t['warnings']],'volume':g})
    return n,s,g
b=51.096800203035767; z=[0.7745661839611685,0.25514226217125574,-0.5787483500779657]; x0=[-0.6324928668877091,0.31245343421761507,-0.7087493384700865]; S=(3*b,2.25*b,-1.5*b); r=1.2068676585803445

J=[(k,N,*S,[b,0,0],z,turn(z,x0,k),r,6*b,'cut',0) for k in range(360)]
with ThreadPoolExecutor(14) as p: Q={k:s for k,s,_ in p.map(go,J)}
L=[k for k in Q if Q[k]=='LOST']; g=[]
for k in L:
    if g and k==g[-1][1]+1: g[-1][1]=k
    else: g.append([k,k])
print({s:list(Q.values()).count(s) for s in set(Q.values())}); print('lost ranges',g)
for t in(5,10,15,20,30,45,60,90,120,180): print(f'turned {t} more: cured {sum(Q[(k+t)%360]=="cut" for k in L)} of {len(L)}',end='; ')
