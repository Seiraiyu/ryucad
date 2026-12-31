import re,glob,os,collections
K=os.path.expanduser('~/s2344-keep/')
def L(p):
    r=collections.defaultdict(list)
    for f in sorted(glob.glob(K+p)):
        for n,l in enumerate(open(f,errors='replace'),1):
            m=re.match(r'H (A\d+ [SIU]) (.*)\n?',l)
            if m: r[m[1]].append((m[2],os.path.basename(f),n))
            elif l.strip(): print('ODD',f,n,repr(l[:120]))
    return r
for v in 'CD':
    o,n,a=L(f'a13-orig/{v}-*'),L(f'chkout-{v}-*'),L(f'a13/{v}-*'); print(v,'orig keys',len(o),'rerun',len(n),'keys with 2+ orig lines',sum(len(x)>1 for x in o.values()))
    for k in sorted(n):
        if not o.get(k) or n[k][0][0]!=o[k][0][0]: print('  ',v,k,'saved',o.get(k),'rerun',n[k],'in a13',a.get(k))
