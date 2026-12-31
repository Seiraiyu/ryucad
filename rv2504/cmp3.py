# new head (n3) against the old head (n2) and main: every result whose outcome differs
import glob,re,collections,os
D='/tmp/rv2504/'
def L(p):
    d={}
    if not os.path.exists(p): return d
    for l in open(p):
        if not re.match(r'RV\w* ',l): continue
        h,_,t=l.partition(' ## '); q=h.split(' | '); d[q[0].strip()]=([x.strip() for x in q[1:]],t.strip())
    return d
E=lambda x:'ERR' in x
tot=collections.Counter(); ex=[]
for f in sorted(glob.glob(D+'o3/n3-*.log')):
    k=os.path.basename(f)[3:]; n=L(f); o=L(D+'o2/n2-'+k); m=L(D+'o2/main-'+k) or L(D+'o/main-'+k)
    c=collections.Counter()
    for i in set(n)&set(o):
        for j,(y,x) in enumerate(zip(n[i][0],o[i][0])):
            z=m[i][0][j] if i in m and j<len(m[i][0]) else None
            t='same' if x==y else ('refused' if E(x) else 'body')+'->'+('refused' if E(y) else 'body')
            if t!='same': t+=' main '+('?' if z is None else 'refused' if E(z) else 'as new' if z==y else 'as old' if z==x else 'third'); ex.append((k,i,t,x[:70],y[:70],(z or '')[:70],n[i][1][:230]))
            c[t]+=1
    print(k,'n3',len(n),'common',len(set(n)&set(o)),'main',len(set(n)&set(m)),dict(c)); tot.update(c)
print(dict(tot))
import json; json.dump(ex,open(D+'diff3.json','w'))
for e in [e for e in ex if 'main as new' not in e[2]][:40]: print(e)
