# release-13p5's grid, the PR's binary only, beside its recorded results.
import json,os,sys,time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0,'/tmp/s2344')
import gridlib as g
which=sys.argv[1]; N=os.environ['NEW']
rec=json.load(open(f'/tmp/cone-grids-2344/{which}.json'))
cs=[{k:v for k,v in c.items() if k not in('old','new')} for c in rec]
print(len(cs),'cases',flush=True); t=time.time()
chunks=[cs[i:i+60] for i in range(0,len(cs),60)]
with ThreadPoolExecutor(int(os.environ.get('W','2'))) as ex:
    n=[y for f in [ex.submit(g.run,N,x) for x in chunks] for y in f.result()]
out=[dict(c,pr=b) for c,b in zip(rec,n)]
json.dump(out,open(f'{os.environ["OUT"]}/{which}.json','w'))
S={'WRONG','noeffect'}
print('recorded new -> pr',Counter((c['new'][0],c['pr'][0]) for c in out))
for nm,f in (('still wrong',lambda c:c['new'][0] in S and c['pr'][0] in S),('wrong, now refused',lambda c:c['new'][0] in S and c['pr'][0]=='refused'),('right, not now',lambda c:c['new'][0]=='right' and c['pr'][0]!='right'),('newly wrong',lambda c:c['new'][0] not in S and c['pr'][0] in S)):
    l=[c for c in out if f(c)]; print('##',nm,len(l))
    for c in l: print('  ',{k:v for k,v in c.items() if k not in('old','new','pr')},c['new'][:2],c['pr'][:2])
print(round(time.time()-t),'s')
