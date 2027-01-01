import json,os,shutil,statistics as st,subprocess,sys,time
fix,old,new,src=sys.argv[1:5]
W='/tmp/ct'; os.makedirs(W,exist_ok=True)
def go(exe,d,*a,t=900):
    e=dict(os.environ,RYUEDA_RUNTIME_DIR=f'{d}-run'); os.makedirs(f'{d}-run',exist_ok=True)
    s=time.time(); p=subprocess.run([exe,*a],cwd=d,env=e,capture_output=True,text=True,timeout=t)
    try: j=json.loads(p.stdout or p.stderr)
    except ValueError: j={'raw':(p.stdout+p.stderr)[:400]}
    return time.time()-s,p.returncode,j
def short(j): return json.dumps(j)[:900]
def compare(name,root,sub,n):
    dirs={}
    for t in('old','new'):
        shutil.copytree(root,f'{W}/{name}-{t}'); dirs[t]=f'{W}/{name}-{t}/{sub}'.rstrip('/')
    ex={'old':old,'new':new}
    b=sorted(os.listdir(dirs['old']+'/boards'))[0]
    j=go(new,dirs['new'],'board','drc',b,'--brief')[2]
    r=(j.get('error',{}).get('details',{}).get('report') or j.get('result') or j)
    print('CT',name,'board',b,'by code',json.dumps(r.get('by_code'))[:700],'truncated',r.get('truncated'),flush=True)
    vias=f"{dirs['old']}/boards/{b}/vias"; v=sorted(os.listdir(vias))[0]; at=json.load(open(f'{vias}/{v}'))['at']; v=v[:-5]
    ops={'hole add':lambda i:['board','hole','add',b,'--at',f'{5+i*0.05:.3f},5','--drill','1','--id',f'zz{i}','--allow-errors','--dry-run','--brief'],
         'via move':lambda i:['board','via','move',b,v,'--to',f'{at[0]/1e6+(i+1)*0.01:.4f},{at[1]/1e6:.4f}','--dry-run','--brief']}
    for op,f in ops.items():
        T={'old':[],'new':[]}; C={'old':[],'new':[]}; stop=time.time()+600
        for t in T: go(ex[t],dirs[t],*f(-1+0))   # warm
        for i in range(n):
            for t in (('old','new') if i%2 else ('new','old')):
                s,c,j=go(ex[t],dirs[t],*f(i+1)); T[t].append(s); C[t].append((c,(j.get('error') or {}).get('code')))
            if time.time()>stop: break
        print('CT',name,op,'n',len(T['old']),*(f"{t} median {st.median(T[t])*1e3:.0f} ms min {min(T[t])*1e3:.0f}" for t in T),'same answers',C['old']==C['new'],C['old'][:2],C['new'][:2],flush=True)
    return dirs,ex,b
# The RP2040 with 1,030 small holes off the board.
base=f'{W}/rp'; shutil.copytree(f'{fix}/rp2040-searched-open',base); bd=base+'/board'; b=os.listdir(bd+'/boards')[0]
ops=[{'at':[-5000000-(i%50)*1000000,(i//50)*1000000],'drill':'0.3','id':f'h{i:04}'} for i in range(1030)]
json.dump(ops,open(bd+'/holes.json','w'))
print('CT setup',short(go(new,bd,'board','hole','add',b,'--ops','@holes.json','--allow-errors','--brief')[2])[:300])
go(new,bd,'daemon','stop'); os.remove(bd+'/holes.json')
dirs,ex,b=compare('rp2040',base,'board',20)
for t in dirs:
    for id in('a0000','z0000'):
        s,c,j=go(ex[t],dirs[t],'board','hole','add',b,'--at','2,2','--drill','0.3','--id',id,'--dry-run','--brief')
        print('CT example',t,id,'exit',c,short(j))
if src!='-':
    p=f'{W}/us'; os.makedirs(p); go(new,p,'init'); print('CT import',short(go(new,p,'import','design',src)[2])[:200]); go(new,p,'daemon','stop')
    compare('us-plus-cpm',p,'',8)
print('CT done')
