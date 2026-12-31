import subprocess as S,os,json,time,threading,random,signal,fcntl,glob,tempfile,sys
T='/tmp/rv-2597-target/debug/'; W=tempfile.mkdtemp(prefix='p',dir='/tmp/rv2597'); R=W+'/run'; C=W+'/c'; os.mkdir(C)
E=dict(os.environ,RYUPLM_RUNTIME_DIR=R,RYUPLM_CONFIG_DIR=W+'/cfg',RYUPLM_IDLE_TIMEOUT='60',GIT_CEILING_DIRECTORIES='/tmp')
def run(a,env={},cwd=None):
    t=time.time(); p=S.run([T+'ryuplm']+a,cwd=cwd or C,env={**E,**env},stdin=S.DEVNULL,capture_output=True,text=True,timeout=200)
    try: v=json.loads(p.stdout)
    except Exception: v={'raw':p.stdout[:300]}
    return p.returncode,v,p.stderr.strip()[:200],time.time()-t
def brief(r): return r[0],(r[1].get('error') or {}).get('code'),str((r[1].get('error') or {}).get('message',''))[:140],r[2][:140],round(r[3],2)
print('init',brief(run(['init'])))
print(brief(run(['settings','edit','--scheme','mech','--pattern',r'MECH-\d{5}','--next-template','MECH-{seq:5}']))); print(brief(run(['settings','edit','--class','machined'])))
new=['item','create','--next','--class','machined','--name']
# 1 kill storm
made=[];killed=0;lk=threading.Lock()
def w(i):
    global killed
    for k in range(12):
        p=S.Popen([T+'ryuplm']+new+[f'w{i}k{k}'],cwd=C,env={**E,**({'RYUPLM_NO_DAEMON':'1'} if i else {})},stdin=S.DEVNULL,stdout=S.PIPE,stderr=S.PIPE,text=True)
        if i and random.random()<.4:
            time.sleep(random.uniform(0,.15)); p.kill(); p.communicate(); killed+=1; continue
        o,_=p.communicate(timeout=100); v=json.loads(o)
        with lk: made.append(v['result']['item']['number'] if v.get('ok') else v['error']['code'])
th=[threading.Thread(target=w,args=(i,)) for i in range(6)]; t=time.time(); [x.start() for x in th]; [x.join() for x in th]
print('1 storm: made',len(made),'distinct',len(set(made)),'killed',killed,'bad',[m for m in made if not m.startswith('MECH')][:3],round(time.time()-t,1),'s; check',brief(run(['check'])))
r=run(['item','list','--limit','500']); s=json.dumps(r[1]); import re; n=re.findall(r'"number": ?"(MECH-\d+)"',s); print('  listed',len(n),'distinct',len(set(n)),'tmp left',[f for f in glob.glob(C+'/**/*',recursive=True) if 'tmp' in os.path.basename(f)][:3])
run(['daemon','stop'])
# 2 stuck holder, daemon queue
f=glob.glob(R+'/*.write.lock'); print('lock files',[os.path.basename(x) for x in f]); h=open(f[0],'r+'); 
ev={'RYU_SESSION_TEST_LOCK_WAIT':'3000'}
print('read starts daemon',brief(run(['item','list'],ev)))
fcntl.flock(h,fcntl.LOCK_EX)
out={}
def q(i): out[i]=brief(run(new+[f'q{i}'],ev))
th=[threading.Thread(target=q,args=(i,)) for i in range(5)]; [x.start() for x in th]; time.sleep(.5)
print('2 read while 5 wait',brief(run(['item','list'],ev))); [x.join() for x in th]
for i in sorted(out,key=lambda i:out[i][4]): print('  daemon write',i,out[i])
# 3 daemon stop while writes wait
out.clear(); th=[threading.Thread(target=q,args=(i,)) for i in range(5)]; [x.start() for x in th]; time.sleep(.7)
print('3 daemon stop with 5 waiting',brief(run(['daemon','stop'],ev))); [x.join() for x in th]
for i in out: print('  ',out[i])
# 4 ctrl-C while waiting alone
p=S.Popen([T+'ryuplm']+new+['cc'],cwd=C,env={**E,'RYUPLM_NO_DAEMON':'1'},stdin=S.DEVNULL,stdout=S.PIPE,stderr=S.PIPE,text=True); time.sleep(6); t=time.time(); p.send_signal(signal.SIGINT); o=p.communicate(timeout=60); print('4 ctrl-C',p.returncode,round(time.time()-t,2),o[0][:200],o[1][:300])
fcntl.flock(h,fcntl.LOCK_UN)
# 5 nowhere to lock
os.mkdir(W+'/ro'); os.chmod(W+'/ro',0o500); print('5 no runtime folder',brief(run(new+['ro'],{'RYUPLM_RUNTIME_DIR':W+'/ro/x','RYUPLM_NO_DAEMON':'1'})))
# 6 holder stopped (SIGSTOP) is still a holder; a symlinked path is the same project
os.symlink(C,W+'/ln'); fcntl.flock(h,fcntl.LOCK_EX); print('6 through a link',brief(run(new+['ln'],{**ev,'RYUPLM_NO_DAEMON':'1'},W+'/ln'))); fcntl.flock(h,fcntl.LOCK_UN)
print('7 after',brief(run(new+['z']))); print(brief(run(['check']))); run(['daemon','stop'])
