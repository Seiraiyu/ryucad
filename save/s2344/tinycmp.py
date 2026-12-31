import re,collections,sys
def rd(v): return {l.split()[0]:l for l in open(f'/tmp/s2344/tiny-{v}')}
def ops(l): return dict(re.findall(r' ([SIU]):(.*?)(?= [SIU]:| \||$)',l))
b,a=rd(sys.argv[1]),rd(sys.argv[2]); c=collections.Counter(); ex=[]
for k in sorted(a.keys()&b.keys()):
    A,B=ops(a[k].split(' | ')[0]),ops(b[k].split(' | ')[0])
    for o in 'SIU':
        c['all',o,B[o].split()[0]]+=1
        if A[o]!=B[o]: c['CHANGED',o,B[o].split()[0],A[o].split()[0]]+=1; ex.append((k,o,B[o][:30],'->',A[o],a[k].split(' | ')[1].strip()))
print(len(a),c); [print(*e) for e in ex[:30]]
