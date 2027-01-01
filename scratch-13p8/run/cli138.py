# cli138.py <ryucad> [<slow project>]: v0.13.8's command-line fixes, each as a user meets them. Parts run side by side.
import fcntl,glob,json,os,shutil,signal,subprocess,sys,tempfile,threading,time
from concurrent.futures import ThreadPoolExecutor
signal.signal(signal.SIGINT,signal.default_int_handler) # a background shell job ignores it, and so would what it starts
X=os.path.realpath(sys.argv[1]); SLOW=os.path.realpath(sys.argv[2]) if len(sys.argv)>2 else None
def box(n):
    d=tempfile.mkdtemp(prefix=f'c138.{n}.',dir='/home/stonelyd/rel13p7/tmp'); os.makedirs(d+'/p'); os.makedirs(d+'/run',0o700)
    e=dict(os.environ,RYUCAD_RUNTIME_DIR=d+'/run',XDG_RUNTIME_DIR=d+'/run',RYUCAD_CACHE_DIR=d+'/cache',RYUCAD_CONFIG_DIR=d+'/config',RYUCAD_IDLE_TIMEOUT='120'); e.pop('RYUCAD_NO_DAEMON',None); return d,e
def last(b):
    try: return json.loads(b.decode().strip().splitlines()[-1])
    except Exception: return {}
def run(d,e,*a):
    t=time.time(); p=subprocess.run([X,*a],capture_output=True,env=e,cwd=d+'/p'); return p.returncode,last(p.stdout),round(time.time()-t,1),p.stderr.decode()[-200:]
def held(d):
    fs=glob.glob(d+'/run/**/*.write.lock',recursive=True)
    if not fs: return None
    f=open(fs[0],'r+'); fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
    open(fs[0][:-len('.write.lock')]+'.writer','w').write(json.dumps({'pid':os.getpid(),'method':'import'})) # as a real holder does
    return f
def names(d,e): return [p.get('part',p) if isinstance(p,dict) else p for p in run(d,e,'part','list')[1].get('result',{}).get('parts',[])]
def two():
    d,e=box('two'); run(d,e,'init','--no-agents-md'); run(d,e,'part','create','p'); ok=[0,0]
    def add(k,x):
        for i in range(25): ok[k]+=run(d,e,'feature','add','p','box','--id',f'{"ab"[k]}{i}','--param','x=1','--param','y=1','--param','z=1',*x)[0]==0
    T=[threading.Thread(target=add,args=a) for a in((0,()),(1,('--no-daemon',)))]; [t.start() for t in T]; [t.join() for t in T]
    n=len(run(d,e,'feature','list','p')[1]['result']['features']); doc=run(d,e,'doctor')[1]; run(d,e,'daemon','stop')
    return f"#2553 two loops of 25: {sum(ok)} answered ok, the part lists {n}; doctor finds {sum('orphan' in json.dumps(x) for x in doc.get('result',{}).get('findings',[]))} orphans -> {'RIGHT' if n==sum(ok)==50 else 'LOST'}"
def busy():
    d,e=box('busy'); run(d,e,'init','--no-agents-md'); run(d,e,'part','create','p'); f=held(d)
    if not f: run(d,e,'daemon','stop'); return 'busy: no write lock in this version'
    with ThreadPoolExecutor(3) as q:
        a=q.submit(run,d,e,'part','create','x'); b=q.submit(run,d,e,'part','create','y','--no-daemon'); time.sleep(3); r=run(d,e,'part','list'); a,b=a.result(),b.result()
    left=names(d,e); f.close(); after=run(d,e,'part','create','x'); run(d,e,'daemon','stop')
    k=lambda o:(o[0],o[1].get('error',{}).get('code'),f'{o[2]} s'); good=k(a)[:2]==k(b)[:2]==(4,'busy') and a[1]['error']['details']=={'pid':os.getpid(),'method':'import'} and left==['p'] and r[0]==0 and after[0]==0
    return f"busy: daemon {k(a)}, --no-daemon {k(b)}; a read meanwhile exit {r[0]} in {r[2]} s; parts {left}; once free exit {after[0]}; no-daemon said {b[3]!r} -> {'RIGHT' if good else 'NOT RIGHT'}"
def waiting():
    d,e=box('wait'); run(d,e,'init','--no-agents-md'); run(d,e,'part','create','p'); f=held(d)
    if not f: run(d,e,'daemon','stop'); return '#2620: no write lock in this version'
    p=subprocess.Popen([X,'part','create','late'],env=e,cwd=d+'/p',stdout=subprocess.PIPE,stderr=subprocess.PIPE); time.sleep(2); p.send_signal(signal.SIGINT); p.wait(20); f.close(); time.sleep(4); left=names(d,e); run(d,e,'daemon','stop')
    return f"#2620 Ctrl+C on a waiting write: exit {p.returncode}, parts 4 s after the lock frees {left} -> {'RIGHT' if left==['p'] else 'WRITTEN ANYWAY'}"
def fell():
    if not SLOW: return '#2587: no slow project given'
    d,e=box('fell'); shutil.rmtree(d+'/p'); shutil.copytree(SLOW,d+'/p'); open(d+'/file','w').close(); e.update(RYUCAD_RUNTIME_DIR=d+'/file/run',XDG_RUNTIME_DIR=d+'/file/run',RAYON_NUM_THREADS='1')
    part=sorted(os.listdir(d+'/p/parts'))[0]; t=time.time(); p=subprocess.Popen([X,'rebuild',part],env=e,cwd=d+'/p',stdout=subprocess.PIPE,stderr=subprocess.PIPE); time.sleep(1.5); running=p.poll() is None; p.send_signal(signal.SIGINT); s=time.time(); o,_=p.communicate(timeout=100); v=last(o)
    return f"#2587 Ctrl+C on a rebuild that fell back ({part}): running {running}, ended {time.time()-s:.1f} s later, exit {p.returncode}, {v.get('error',{}).get('code') or 'ok'}, answered {v.get('error',{}).get('details',{}).get('answered')}, warnings {str(v.get('warnings'))[:90]}"
if __name__=='__main__':
    print(run('/tmp','' or dict(os.environ),'--version')[1] if 0 else subprocess.run([X,'--version'],capture_output=True,text=True).stdout[:120])
    with ThreadPoolExecutor(4) as q:
        for r in q.map(lambda g:g(),(two,busy,waiting,fell)): print(r,flush=True)
