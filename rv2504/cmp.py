# cmp.py: outcomes on main and new; writes the indices that differ to diff-<fam>-<kind>.txt
import glob,re,collections,os
D='/tmp/rv2504/'
def L(p):
    d={}
    for l in open(p):
        if l.startswith('RV '):
            h,_,t=l.partition(' ## '); q=h.split(' | '); d[int(q[0].split()[3])]=(q[1:],t.strip())
    return d
tot=collections.Counter()
for f in sorted(glob.glob(D+'o/main-*.log')):
    g=f.replace('/main-','/new-'); a=L(f); b=L(g) if os.path.exists(g) else {}
    k=sorted(set(a)&set(b)); c=collections.Counter(); diff=[]
    for i in k:
        for x,y in zip(a[i][0],b[i][0]):
            t='same' if x==y else 'refused now' if 'ERR' in y and 'ERR' not in x else 'built now' if 'ERR' in x and 'ERR' not in y else 'other body' if 'ERR' not in x else 'other refusal'
            c[t]+=1
            if t!='same': diff.append(i)
    e=sum('ERR' in x for v in a.values() for x in v[0]); n=3*len(a)
    print(os.path.basename(f)[5:-4],'main:',n,'results,',e,'refused | common',3*len(k),dict(c)); tot.update(c)
    open(D+'diff-'+os.path.basename(f)[5:-4]+'.txt','w').write(' '.join(map(str,sorted(set(diff)))))
print(dict(tot))
