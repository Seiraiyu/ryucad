import re,glob,collections
O='/tmp/s2344/j2/'
R={}
for f in glob.glob(O+'out/[BN]J-*'):
    v,k=re.match(r'(.)J-(\w+)\.k',f.split('/')[-1]).groups()
    for l in open(f,errors='replace'):
        if 'panick' in l: print('PANIC',f,l[:200]); continue
        m=re.match(r'J2 (.*?) \| (.*)',l) if k!='sw' else re.match(r'J2 (RVC .*? / (?:alone|both|other way)) \| (.*)',l)
        if m: R[v,k,m[1]]=m[2]
tot=collections.Counter(); look=[]
for k in ['aim','rt','mt','sph','sw']:
    c=collections.Counter()
    for key in open(O+k+'.keys').read().split('\n'):
        if not key: continue
        t=[]
        for v in 'BN':
            r=R.get((v,k,key)); t.append('MISSING' if r is None else 'refused' if r=='refused' else r.split()[0])
        c[tuple(t)]+=1
        if any(x not in('refused','RIGHT','WRONG') for x in t) or t[1]=='WRONG' or (t[0]=='RIGHT' and t[1]!='RIGHT'): look.append((k,key,t))
    print('==',k); [print('  ',n,'main',a,'-> new',b) for (a,b),n in sorted(c.items(),key=lambda z:-z[1])]
print(len(look),'to look at')
cc=collections.Counter((k,*t) for k,_,t in look)
seen=collections.Counter()
for k,key,t in look:
    g=(k,*t); seen[g]+=1
    if seen[g]<=6: print(k,key,t,'\n    B',R.get(('B',k,key),'')[:300],'\n    N',R.get(('N',k,key),'')[:300])
