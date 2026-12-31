exec(open('/tmp/s2344/h2loss.py').read().split('for tag in')[0])
rows=[]
for l in open('/tmp/s2344/j2/h2B',errors='replace'):
    m=re.search(r'L2 (\d+)([SIU]) k(\d) .* s\[(.*?)\] b(\d) d(\S+)nm out(\S+)nm f(\d+) ?(\S*)',l)
    if m and m[9]=='part':
        k=(m[5],int(m[1]),m[2]); rows.append((k,m[3],[float(x) for x in m[4].split(',')],float(m[6]),float(m[7]),B[k]==N[k]))
for o in 'SIU':
    q=sorted((r[4],r[0],r[3],r[2]) for r in rows if r[0][2]==o and r[5])
    import bisect
    v=[x[0] for x in q]; print(o,len(q),[ (t,sum(a<=t for a in v)) for t in (100,300,1000,1300,2000,5000,1e5,1e9)])
    for x in q: 
        if x[0]>1000 and o in'US': print('  ',x) if x[0]>1250 or o=='S' else 0
    if o=='U': print('  biggest box edge', max(max(x[3]) for x in q))
print('---')
u=[r for r in rows if r[0][2]=='U' and r[5]]
import collections
print(len(u), collections.Counter(r[0][0] for r in u), collections.Counter(r[1] for r in u))
bins=[(20,100),(100,300),(300,600),(600,800),(800,1000),(1000,2000)]
for lo,hi in bins: print(lo,hi,sum(lo<=r[4]<hi for r in u), 'of', sum(1 for r in rows if 0))
# clean ones: post lid square, big and far out
for r in sorted(u,key=lambda r:-r[4]*min(r[2]))[:8]: print(r)
