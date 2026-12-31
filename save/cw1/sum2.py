import re,glob,collections,os
K=os.path.expanduser('~/s2344-keep/'); g={}; exec(open(K+'cmp179.py').read().split("print(len(K)")[0],g); mk=g['mk']; w=g['w']
R={}
for v in 'PM':
    R[v]={}
    for f in glob.glob(K+f'm179/{v}-*'):
        for l in open(f,errors='replace'):
            m=re.match(r'J2 (A\d+ [SIU]) \| (\S+)(.*)',l)
            if m: R[v][m[1]]=(m[2],m[3])
            else: print('ODD',l[:200])
for v in 'PM': print(v,len(R[v]),'missing',len(set(w)-R[v].keys()))
print('group, main before #2523, after:'); 
for k,n in sorted(collections.Counter((('main too' if k in mk else '0.13 only'),R['P'][k][0],R['M'][k][0]) for k in w if k in R['P'] and k in R['M']).items()): print(n,k)
for k in sorted(w):
    if k not in mk and R['M'].get(k,('?',''))[0]!='refused': print(k,R['P'][k][0],R['M'][k][0],R['M'][k][1][:170])
