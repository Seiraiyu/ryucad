import sys,re,collections
def rd(f):
    d={}
    for l in open(f):
        if l.startswith('R '): d[int(l.split()[1])]=l.strip()
    return d
m,n=map(rd,sys.argv[1:3]); k=sorted(set(m)&set(n))
c=collections.Counter(); ex=collections.defaultdict(list)
for s in k:
    a,b=m[s],n[s]; t='same' if a==b else 'differ'
    t+=' main '+('BAD' if 'BAD' in a else 'PANIC' if 'PANIC' in a else 'ok')+' new '+('BAD' if 'BAD' in b else 'PANIC' if 'PANIC' in b else 'ok')
    c[t]+=1; ex[t].append((a,b))
print(len(m),len(n),len(k),'seeds',sum(x.count('ok:')+x.count('BAD') for x in n.values()),'bodies',sum(x.count('no:') for x in n.values()),'refused')
for t,v in c.items():
    print('#',t,v)
    if t!='same main ok new ok':
        for a,b in ex[t][:6]: print('  M',a[-800:]);print('  N',b[-800:])
