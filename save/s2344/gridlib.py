import json,math,os,subprocess,sys,tempfile,time
from concurrent.futures import ThreadPoolExecutor
O=os.environ['OLD']; N=os.environ['NEW']; OUT=os.environ.get('OUT','.')
def cases():
    for r,h in ((10,3),(10,10),(10,17.5),(10,20),(100,100)):
        for wf in (.005,.01,.02,.03,.05,.1,.3,1):
            w=wf*r
            for dn,d in (('axis',0),('around',-w/2),('.1',.1*r),('.3',.3*r),('.6',.6*r),('.8',.8*r)):
                if d+w>1.35*r and d>0: continue
                for yn,y in (('inline',0),('centred',-w/2),('off',-w/3)):
                    for turn in (0,30):
                        for mode in ('blind','through'):
                            s=h*(1-max(d,0)/r) # surface height there
                            z0=s/2 if mode=='blind' else -1
                            if dn in('axis','around') and mode=='blind': z0=h*.6
                            for op in ('subtract','intersect','boxcone','union'):
                                yield dict(r=r,h=h,w=round(w,6),d=round(d,6),dn=dn,y=round(y,6),yn=yn,turn=turn,mode=mode,op=op,z0=round(z0,6),hz=round(h+5-z0,6))
def inter(c,n=70):
    w=c['w'];wy=c.get('wy',w);t=0
    for i in range(n):
        x=c['d']+(i+.5)*w/n
        for j in range(n):
            y=c['y']+(j+.5)*wy/n
            t+=max(0,c['h']*(1-math.hypot(x,y)/c['r'])-max(0,c['z0']))
    return t*w*wy/n/n
def write(root,k,c):
    p=f'{root}/parts/p{k}'; os.makedirs(p+'/features')
    a=math.radians(c['turn']); cs,sn=math.cos(a),math.sin(a)
    n=math.hypot(cs,sn); mm=lambda v:f'{v:.9f}'.rstrip('0').rstrip('.')+' mm'
    ox=c['d']*cs-c['y']*sn; oy=c['d']*sn+c['y']*cs
    pl=lambda o,x:{"origin":o,"x":x,"z":[0,0,1]}
    t,u=('b','c') if c['op']=='boxcone' else ('c','b')
    f={'c':{"format":1,"kind":"ryucad.feature","type":"cone","params":{"radius":mm(c['r']),"height":mm(c['h'])},"placement":pl(["0 mm"]*3,[1,0,0])},
       'b':{"format":1,"kind":"ryucad.feature","type":"box","params":{"x":mm(c['w']),"y":mm(c.get('wy',c['w'])),"z":mm(c['hz'])},"placement":pl([mm(ox),mm(oy),mm(c['z0'])],[1,0,0] if not c['turn'] else [cs,sn,0])},
       'o':{"format":3,"kind":"ryucad.feature","type":"boolean","op":{'boxcone':'subtract','union':'unite'}.get(c['op'],c['op']),"target":t,"tools":[u]}}
    for i,v in f.items(): open(f'{p}/features/{i}.json','w').write(json.dumps(v,indent=2,sort_keys=True)+'\n')
    open(p+'/part.json','w').write(json.dumps({"features":["c","b","o"],"format":1,"kind":"ryucad.part"},indent=2)+'\n')
def run(exe,cs):
    root=os.path.abspath(tempfile.mkdtemp(dir=OUT)); env=dict(os.environ,RYUCAD_NO_DAEMON='1',RYUCAD_CACHE_DIR=root+'/cache',RAYON_NUM_THREADS='1')
    subprocess.run([exe,'init'],cwd=root,env=env,check=True,capture_output=True)
    os.makedirs(root+'/parts',exist_ok=True)
    for k,c in enumerate(cs): write(root,k,c)
    q=''.join(json.dumps({"jsonrpc":"2.0","id":f'{m}{k}',"method":m,"params":({"of":f'p{k}'} if m=='mass' else {"part":f'p{k}'})})+'\n' for k in range(len(cs)) for m in('rebuild','mass'))
    p=subprocess.run([exe,'session','--stdio'],cwd=root,env=env,input=q,capture_output=True,text=True)
    a={}
    for l in p.stdout.splitlines():
        v=json.loads(l)
        if 'id' in v: a[v['id']]=v
    out=[]
    for k,c in enumerate(cs):
        rb=a.get(f'rebuild{k}',{}); ms=a.get(f'mass{k}',{})
        out.append(judge(c,rb,ms))
    return out
def judge(c,rb,ms):
    if 'result' not in rb: import re; return 'refused',','.join(sorted(set(re.findall(r'"code": "(\w+)"',json.dumps(rb)))-{'rebuild_failed'})),None
    part=rb['result']['parts'][0]; txt=json.dumps(rb)
    if part['failed']:
        o=[f for f in part['features'] if not f['ok']]
        return 'refused',(o[0].get('error') or {}).get('code','?') if o else '?',None
    if 'result' not in ms: return 'refused','mass:'+json.dumps(ms)[:150],None
    V=ms['result']['volume']['m3']*1e9; b=ms['result']['volume'].get('bound_m3',0)*1e9
    I=c['I']; C=math.pi*c['r']**2*c['h']/3; B=c['w']*c.get('wy',c['w'])*c['hz']
    want={'subtract':C-I,'intersect':I,'boxcone':B-I,'union':C+B-I}[c['op']]
    if 'feature_no_effect' in txt: return 'noeffect','',V
    return ('right' if abs(V-want)<=max(.03*I,2e-9*C) else 'WRONG'),f'{V:.6g} want {want:.6g} I {I:.4g}',V
def plane():
    # large blocks with a side 0 to 0.2 mm off the plane through the cone's axis
    for r,h in ((100,100),(100,30),(50,100),(10,20),(10,3)):
        for wf,wyf in ((.2,.5),(.5,.2)):
            for dn,d in (('.1',.1*r),('.3',.3*r),('.6',.6*r)):
                for y in (0,.001,-.001,.05,-.05,.1,-.1,.2,-.2):
                    for turn in (0,30):
                        for mode in ('blind','through'):
                            z0=h*(1-d/r)/2 if mode=='blind' else -1
                            for op in ('subtract','intersect','boxcone','union'):
                                yield dict(r=r,h=h,w=wf*r,wy=wyf*r,d=round(d,6),dn=dn,y=y,yn=f'side {y}',turn=turn,mode=mode,op=op,z0=round(z0,6),hz=round(h+5-z0,6))
def tip():
    for r,h in ((10,3),(10,10),(10,17.5),(10,20),(10,50),(100,100)):
        for wf in (.01,.1,.3,1,5):
            w=wf*r
            for dn,d in (('axis',0),('around',-w/2),('near',.001)):
                for yn,y in (('inline',0),('centred',-w/2)):
                    for turn in (0,30,45):
                        for mode,z0 in (('blind',h*.6),('through',-1)):
                            for op in ('subtract','intersect','boxcone','union'):
                                yield dict(r=r,h=h,w=round(w,6),d=round(d,6),dn=dn,y=round(y,6),yn=yn,turn=turn,mode=mode,op=op,z0=round(z0,6),hz=round(h+5-z0,6))
if __name__=='__main__':
    which=sys.argv[1]
    cs=list(tip()) if which=='tip' else list(plane()) if which=='plane' else [c for c in cases() if c['dn'] not in('axis','around')]
    lim=int(os.environ.get('LIMIT','0'))
    if lim: cs=cs[::max(1,len(cs)//lim)|1]
    memo={}
    for c in cs:
        key=(c['r'],c['h'],c['w'],c.get('wy'),c['d'],c['y'],c['z0'])
        if key not in memo: memo[key]=inter(c)
        c['I']=memo[key]
    cs=[c for c in cs if c['I']>0]; print(len(cs),'cases',flush=True)
    chunks=[cs[i:i+60] for i in range(0,len(cs),60)]; t=time.time()
    with ThreadPoolExecutor(int(os.environ.get('W','4'))) as ex:
        fo=[ex.submit(run,O,x) for x in chunks]; fn=[ex.submit(run,N,x) for x in chunks]
        o=[y for f in fo for y in f.result()]; n=[y for f in fn for y in f.result()]
    json.dump([dict(c,old=a,new=b) for c,a,b in zip(cs,o,n)],open(OUT+'/'+which+'.json','w'))
    from collections import Counter
    for op in ('subtract','intersect','boxcone','union'):
        print(op,dict(Counter((a[0],b[0]) for c,a,b in zip(cs,o,n) if c['op']==op)))
    print(round(time.time()-t),'s')
