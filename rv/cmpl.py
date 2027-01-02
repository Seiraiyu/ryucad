import sys,collections
def load(f):
    d={}
    for l in open(f):
        t=l.split(' ',2)
        if t[0]=="R": d[int(t[1].strip())]=(t[2] if len(t)>2 else '').strip()
    return d
m,n=load(sys.argv[1]),load(sys.argv[2]); ks=sorted(m.keys()&n.keys()); C=collections.Counter(); ex=collections.defaultdict(list)
def parts(s):   # chain | after steps
    i=s.find(' a0:'); return (s,'') if i<0 else (s[:i],s[i:])
def st(x): return 'PANIC' if 'PANIC' in x else 'BAD' if 'BAD' in x else 'refused' if ':no:' in x or x.startswith('no') else 'ok'
import re
for k in ks:
    (a,af),(b,bf)=parts(m[k]),parts(n[k]); c="chain same "+("bad" if 'BAD' in a else "panic" if 'PANIC' in a else "") if a==b else f"chain differs: {'bad' if 'BAD' in a else 'PANIC' if 'PANIC' in a else 'fine'} -> {'bad' if 'BAD' in b else 'PANIC' if 'PANIC' in b else 'fine'}"
    C[c]+=1
    if a!=b or 'BAD' in b or 'PANIC' in b: ex[c].append((k,a[-500:],b[-700:]))
    sp=lambda f:{x.split(':',1)[0]:x for x in re.split(r' (?=[ab]\d:)',f.strip()) if x}
    x,y=sp(af),sp(bf)
    for s in y:
        o=st(x[s]) if s in x else 'none'; q=f"after {s[0]}: {o} -> {st(y[s])}"+('' if x.get(s)!=y[s] else ' same'); C[q]+=1
        if (st(y[s]) in('BAD','PANIC')) or (o=='ok' and x[s]!=y[s]): ex[q].append((k,x.get(s,'')[:300],y[s][:900]))
print("compared",len(ks)); [print(f"{v:7} {c}") for c,v in sorted(C.items())]
for c in ex: print("==",c); [print("  ",e) for e in ex[c][:6]]
