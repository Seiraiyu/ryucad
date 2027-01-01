import json,os,shutil,statistics as st,subprocess,time,sys
new,old,src=sys.argv[1:4]
def go(x,d,*a):
    e=dict(os.environ,RYUEDA_RUNTIME_DIR=d+'-run'); os.makedirs(d+'-run',exist_ok=True,mode=0o700)
    t=time.time(); p=subprocess.run([x,*a],cwd=d,env=e,capture_output=True,text=True); return time.time()-t,p.returncode,p.stdout or p.stderr
W='/tmp/us'; os.makedirs(W); go(new,W,'init')
s,c,_=go(new,W,'import','design',src); print('TM import new',round(s,1),c,flush=True); go(new,W,'daemon','stop')
b=os.listdir(W+'/boards')[0]; v=sorted(os.listdir(f'{W}/boards/{b}/vias'))[0]; at=json.load(open(f'{W}/boards/{b}/vias/{v}'))['at']
D={}
for t in('old','new'): shutil.copytree(W,f'/tmp/us-{t}'); D[t]=f'/tmp/us-{t}'
X={'old':old,'new':new}; out={}
for r in range(3):
    for t in(('old','new') if r%2 else ('new','old')):
        s,c,o=go(X[t],D[t],'--no-daemon','board','drc',b); out.setdefault(('drc',t),[]).append(s); D[t,'drc']=o
print('TM drc same',D['old','drc']==D['new','drc'])
mv=lambda i:('board','via','move',b,v[:-5],'--to',f'{at[0]/1e6+(i+1)*.01:.4f},{at[1]/1e6:.4f}','--dry-run','--brief')
for t in('old','new'): go(X[t],D[t],*mv(0))
for r in range(3):
    for t in(('old','new') if r%2 else ('new','old')):
        s,c,o=go(X[t],D[t],*mv(r+1)); out.setdefault(('via move',t),[]).append(s); print('TM exit',t,c)
for k,v in out.items(): print('TM us-plus-cpm',*k,'median',round(st.median(v),2),'all',[round(x,2) for x in v])
