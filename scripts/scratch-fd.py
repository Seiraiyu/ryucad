# fd.py <set> <pro file> <base exe> <new exe> <out>: one import by base, checked by both; every finding gone, new or changed, with both exes' measure.
import json,subprocess,sys,os,collections
s,pro,A,B,out=sys.argv[1:]; p=f'{out}/{s}'; os.makedirs(p)
os.environ.update(RYUEDA_NO_DAEMON='1',GIT_CEILING_DIRECTORIES=os.path.abspath(out))
def run(x,*a):
    r=subprocess.run([x,'-C',p,*a],capture_output=True,text=True)
    return json.loads(r.stdout or r.stderr)
run(A,'init'); run(A,'import','design',pro)
b=sorted(os.listdir(p+'/boards'))[0]
def drc(x,n):
    import time; t=time.time(); r=drc_(x,n); print('drc',n,round(time.time()-t),'s'); return r
def drc_(x,n):
    v=run(x,'board','drc',b); json.dump(v,open(f'{out}/{s}.{n}.json','w'))
    return v.get('result') or v['error']['details'].get('report') or v
ra,rb=drc(A,'base'),drc(B,'new')
def key(y): d=y.get('details') or {}; return json.dumps([y['code'],y['severity'],y.get('refs'),d.get('layer') or d.get('layers'),d.get('rule_kind'),d.get('rule')])
def group(r):
    g=collections.defaultdict(list)
    for y in r['findings']: g[key(y)].append(y)
    return g
a,c=group(ra),group(rb)
def n(r): return {k:r.get(k) for k in('errors','warnings')},len(r['findings']),'truncated',r.get('truncated')
print('==',s,'base',n(ra),'new',n(rb))
def measure(x,y):
    h=y['code']=='drc_hole_spacing'; rs=[q.split(':',1)[-1] for q in y['refs']]
    if h: rs=[q if q.startswith('hole/') else q+'#hole' for q in rs]
    v=run(x,'board','measure',b,*rs); v=v.get('result') or v; l=(y.get('details') or {}).get('layer')
    return [q for q in v.get('layers',[]) if h or q.get('layer')==l] or v
def show(w,y,both=True):
    print(w,y['code'],y['severity'],y.get('refs'),json.dumps(y.get('details')))
    if both and len(y.get('refs') or [])==2:
        print('   base measures',json.dumps(measure(A,y))[:700]); print('   new measures ',json.dumps(measure(B,y))[:700])
ch=0
for k in sorted(set(a)|set(c)):
    x,y=a.get(k,[]),c.get(k,[])
    if len(x)>len(y): [show('GONE',q) for q in x[len(y):]]
    elif len(y)>len(x): [show('NEW',q) for q in y[len(x):]]
    for q,r in zip(x,y):
        d,e=q.get('details') or {},r.get('details') or {}
        f={z:(d.get(z),e.get(z)) for z in set(d)|set(e) if d.get(z)!=e.get(z)}
        if f: ch+=1; print('CHANGED',q['code'],q.get('refs'),'rule',e.get('rule_nm'),json.dumps(f))
print('--',s,'changed',ch)
