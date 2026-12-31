import glob,re,collections
R={};T=collections.defaultdict(lambda:[0,0]);c=collections.Counter()
for f in glob.glob('ord/*.log'):
    w=f[4]
    for l in open(f):
        l=l.replace('test ord ... ','')
        if not l.startswith('ORD '): continue
        k,v=l[4:].split(' = ',1); r,ms=v.rsplit(' ms ',1); R.setdefault(k,{})[w]=(r,float(ms)); T[k.split()[0]]['MP'.index(w)]+=float(ms)
for k,v in R.items():
    if len(v)<2: c['one']+=1; continue
    same=v['M'][0]==v['P'][0]; op=k.split()[-1]; c[(op,'same' if same else 'DIFF','E' if v['M'][0].startswith('E') else 'body')]+=1
    if not same: print('DIFF',k,v['M'][0],'->',v['P'][0])
print(sorted(map(str,c.items())))
for f,(a,b) in sorted(T.items(),key=lambda x:-x[1][0])[:12]: print(f,round(a),round(b),f'{b/a:.3f}')
print('all',sum(x[0] for x in T.values()),sum(x[1] for x in T.values()))
