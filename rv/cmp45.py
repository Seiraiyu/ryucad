import sys,re,collections
def load(f):
    d={}
    for l in open(f):
        if l.startswith("R "):
            t=l.split(' ',8); d[int(t[1]),t[2]]=(t[3],t[4],t[5],int(t[6][:-2]),' '.join(t[7:]).strip())
    return d
m,n=load(sys.argv[1]),load(sys.argv[2]); ks=sorted(m.keys()&n.keys()); print("compared",len(ks),"ms main",sum(m[k][3] for k in ks),"new",sum(n[k][3] for k in ks))
def w(s):
    x=re.search(r'bad(\d+) wrong (\d+) of (\d+) deep (\d+)',s); return tuple(map(int,x.groups())) if x else None
def right(s): x=w(s); return x[0]==0 and (x[1]==0 or x[3]<40 or x[1]<=2)
C=collections.Counter(); ex=collections.defaultdict(list)
for k in ks:
    a,b=m[k][4],n[k][4]; kind=m[k][0].rsplit('/',1)[0]
    oa,ob=a.startswith("OK"),b.startswith("OK")
    if oa and ob: c="same right" if a.split()[1]==b.split()[1] and right(b) else "same wrong" if a.split()[1]==b.split()[1] else f"changed {'right' if right(a) else 'wrong'}->{'right' if right(b) else 'wrong'}"
    elif oa: c="NEWLY REFUSED, main "+("right" if right(a) else "wrong")
    elif ob: c="newly built "+("right" if right(b) else "WRONG")
    else: c="both refused" + ("" if a==b else ", otherwise")
    if "PANIC" in b: c="PANIC "+c
    C[c]+=1; C[c,kind.split('/')[0]]+=1; ex[c].append((k,m[k][:3],a[:230],b[:230]))
for c,v in sorted(C.items(),key=str): 
    if isinstance(c,str): print(f"{v:7} {c}   ",{q[1]:x for q,x in C.items() if isinstance(q,tuple) and q[0]==c})
for c in ex:
    if c not in("same right","both refused"):
        print("==",c)
        for e in ex[c][:12 if c.isupper() or "NEWLY" in c or "->wrong" in c or "WRONG" in c else 4]: print("  ",e)
