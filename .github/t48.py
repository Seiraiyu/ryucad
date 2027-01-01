# t48.py <new> <old> <corpus> same|time [name...]: every pinned board imported
# by both into the same empty project, each file and answer compared byte for
# byte; and three boards timed, alternating, with their peak memory.
import sys,os,subprocess,shutil,hashlib,json,time,re,statistics
new,old,corpus,mode=sys.argv[1:5]; names=sys.argv[5:]
W=os.environ.get('T48',os.path.expanduser('~/t48')); os.makedirs(W,exist_ok=True)
D=os.environ.get('T48_DAEMON')
env=dict(os.environ)
if D: env.update(RYUEDA_RUNTIME_DIR='/tmp/t48run',RYUEDA_IDLE_TIMEOUT='600')
else: env['RYUEDA_NO_DAEMON']='1'
def sources():
    for r,d,f in sorted(os.walk(corpus)):
        if '/.src' in r or '/altium/' in r+'/' : continue
        for x in sorted(f):
            l=x.lower()
            if l.endswith(('.prjpcb','.kicad_pro')) or ('/cadence/' in r+'/' and l.endswith(('.xml','.cvg','.edf','.edn'))):
                p=os.path.join(r,x); yield os.path.relpath(p,corpus),p
def run(exe,args,cwd):
    t=time.time(); p=subprocess.Popen([exe]+args,cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
    out=p.stdout.read(); _,st,ru=os.wait4(p.pid,0); p.returncode=st
    return out,time.time()-t,ru.ru_maxrss/1024
base=W+'/base'; shutil.rmtree(base,True); os.makedirs(base); run(old,['init'],base)
if D: subprocess.run([old,'daemon','stop'],cwd=base,env=env,stdout=subprocess.DEVNULL)
def once(exe,src,update=False):
    p=W+'/p'; shutil.rmtree(p,True); shutil.copytree(base,p)
    out,t,m=run(exe,['import','design',src],p); got=[out]
    if update:
        try: got.append(run(exe,['import','update',json.loads(out)['result']['name']],p)[0])
        except KeyError: pass
    if D: subprocess.run([exe,'daemon','stop'],cwd=p,env=env,stdout=subprocess.DEVNULL)
    tree={}
    assert not any(x.endswith('.tmp') for _,_,f in os.walk(p) for x in f)
    for r,_,f in os.walk(p):
        for x in f:
            q=os.path.join(r,x); tree[os.path.relpath(q,p)]=hashlib.sha256(open(q,'rb').read()).hexdigest()
    return got,tree,t,m
bad=0
for n,src in sources():
    if names and not any(k in n for k in names): continue
    if mode=='same':
        a=once(new,src,True); b=once(old,src,True); ok=a[0]==b[0] and a[1]==b[1]; bad+=not ok
        r=json.loads(a[0][0])
        print('SAME' if ok else 'DIFF',n,len(a[1]),'files', 'imported' if r['ok'] else r['error']['code'],'%.1f s, was %.1f'%(a[2],b[2]),flush=True)
        if not ok: print('   ',[k for k in sorted(set(a[1])|set(b[1])) if a[1].get(k)!=b[1].get(k)][:8],[x==y for x,y in zip(a[0],b[0])])
    else:
        t={'new':[],'old':[]}
        for i in range(3):
            for k,e in (('new',new),('old',old)) if i%2==0 else (('old',old),('new',new)): t[k].append(once(e,src)[2:])
        for k in ('old','new'): print('TM',n,k,'median %.1f s, peak %.0f MB'%(statistics.median(x[0] for x in t[k]),statistics.median(x[1] for x in t[k])),[round(x[0],1) for x in t[k]],flush=True)
print('BAD',bad)
