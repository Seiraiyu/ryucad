import sys,re,glob,collections,os
K=os.path.expanduser('~/s2344-keep/'); g={}; exec(open(K+'cmp179.py').read().split("print(len(K)")[0],g); mk=g['mk']
def rd(p):
    r={}
    for f in glob.glob(K+p):
        for l in open(f,errors='replace'):
            m=re.match(r'J2 (A\d+ [SIU]) \| (\S+)(.*)',l)
            if m: r[m[1]]=(m[2],m[3])
            else: print('ODD',l[:200])
    return r
d=sys.argv[1]; J,F=rd(d+'/j-*'),rd(d+'/k-*'); want=set(open(K+sys.argv[2]).read().split('\n'))-{''}
print('rows',len(J),'missing',sorted(want-J.keys()),'extra',len(J.keys()-want))
fin={k:(F.get(k,J[k]) if J[k][0]!='WRONG' else J[k]) for k in J}
print('first pass',collections.Counter(v[0] for v in J.values())); print('final',collections.Counter((('main too' if k in mk else '0.13 only'),v[0]) for k,v in fin.items()))
deep=sorted((float(re.search(r'deep (\S+)',v[1])[1]),k) for k,v in fin.items() if v[0]=='WRONG'); print('shallowest wrong',deep[:12])
for k,v in sorted(fin.items()):
    if v[0]!='WRONG' or d=='jctl': 
        if v[0]!='RIGHT' or d!='jctl': print(k,'first',J[k][0],'| final',v[0],v[1][:260])
