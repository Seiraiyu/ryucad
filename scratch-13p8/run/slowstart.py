# slowstart.py <ryucad>: #1875. The daemon a read starts is stopped for 12 s as it starts, then let go
import subprocess,sys,os,time,tempfile,signal,json
B=sys.argv[1]; T=tempfile.mkdtemp(prefix='ss.'); E=dict(os.environ,HOME=T,XDG_RUNTIME_DIR=T+'/r',RYUCAD_CACHE_DIR=T+'/c',XDG_CONFIG_HOME=T+'/g',XDG_STATE_HOME=T+'/s',XDG_CACHE_HOME=T+'/h'); E.pop('RYUCAD_NO_DAEMON',None)
os.mkdir(T+'/r',0o700); P=T+'/p'; os.mkdir(P)
r=lambda *a:subprocess.run([B,*a],cwd=P,env=E,capture_output=True,text=True)
print(r('--no-daemon','init','--no-agents-md').returncode, r('--no-daemon','part','create','p').returncode)
t=time.time(); p=subprocess.Popen([B,'part','list'],cwd=P,env=E,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True); d=None
while not d and time.time()-t<5:
    for i in os.listdir('/proc'):
        if i.isdigit() and int(i)>p.pid:
            try: c=open(f'/proc/{i}/cmdline').read().split('\0'); e=os.stat(f'/proc/{i}').st_uid
            except OSError: continue
            if c[0]==B and 'daemon' in c: d=int(i); os.kill(d,signal.SIGSTOP); break
print('daemon stopped after',round(time.time()-t,3) if d else None)
w=0
while p.poll() is None and time.time()-t<12: time.sleep(.05)
if p.poll() is None: print('still waiting at 12 s')
try: d and os.kill(d,signal.SIGCONT)
except ProcessLookupError: print('the daemon is gone')
o,e=p.communicate(timeout=60); print('ended',round(time.time()-t,1),'s exit',p.returncode,(o+e)[:500])
r('daemon','stop')
