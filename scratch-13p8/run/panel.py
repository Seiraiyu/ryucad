# panel.py <old> <new>: the 200-hole panel rebuilt cold 40 times each in turn, and a small command as a yardstick, no daemon
import subprocess,sys,os,time,tempfile,shutil
from statistics import median as m
P=os.path.realpath('scratch-13p7/projects/panel-case'); W=tempfile.mkdtemp(prefix='pn.',dir='tmp'); W=os.path.realpath(W)
D=W+'/p'; shutil.copytree(P,D); S=W+'/s'; E=dict(os.environ,RYUCAD_NO_DAEMON='1'); R={}
B={'old':sys.argv[1],'new':sys.argv[2]}
subprocess.run([B['old'],'init','--no-agents-md',S],capture_output=True,env=E); os.makedirs(S,exist_ok=True)
subprocess.run([B['old'],'init','--no-agents-md'],cwd=S,capture_output=True,env=E); subprocess.run([B['old'],'part','create','e'],cwd=S,capture_output=True,env=E)
def t(k,cwd,*a):
    c=W+'/c'; shutil.rmtree(c,ignore_errors=True); s=time.perf_counter(); p=subprocess.run([B[k],*a],cwd=cwd,env=dict(E,RYUCAD_CACHE_DIR=c),capture_output=True,text=True); return (time.perf_counter()-s)*1e3,p.returncode
for i in range(40):
    for k in (('old','new') if i%2 else ('new','old')):
        for n,cwd,a in (('panel rebuild',D,('rebuild',)),('empty rebuild',S,('rebuild',)),('part list',S,('part','list')),('version',S,('--version',))):
            v,c=t(k,cwd,*a); R.setdefault(n,{}).setdefault(k,[]).append(v); R[n].setdefault('codes',set()).add(c)
for n,r in R.items():
    o,w=sorted(r['old']),sorted(r['new']); print(f"{n}: old median {m(o):.1f} ms ({o[4]:.1f} to {o[35]:.1f}), new {m(w):.1f} ({w[4]:.1f} to {w[35]:.1f}), new slower in {sum(b>a for a,b in zip(r['old'],r['new']))} of 40, exit {r['codes']}")
shutil.rmtree(W)
