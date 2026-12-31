import re,glob,collections,os
K=os.path.expanduser('~/s2344-keep/')
def rd(p):
    r={}
    for f in glob.glob(K+p):
        for l in open(f,errors='replace'):
            m=re.match(r'J2 (A\d+ [SIU]) \| (\S+)(.*)',l)
            if m: r[m[1]]=(m[2],m[3])
            else: print('ODD',f,l[:200])
    return r
want=[k for k in open(K+'a13/keys').read().split('\n') if k]; old=set(open(K+'k179').read().split('\n'))
JC,JD,KC=rd('a13/j-C-*'),rd('a13/j-D-*'),rd('a13/k-C-*'); print(len(want),'missing C',sorted(set(want)-JC.keys()),'missing D',len(set(want)-JD.keys()))
print('D',collections.Counter(v[0] for v in JD.values())); print('C first',collections.Counter(v[0] for v in JC.values()))
new=[k for k in want if k not in old]; print('new',len(new),collections.Counter(JC[k][0] for k in new if k in JC))
deep=sorted((float(re.search(r'deep (\S+)',JC[k][1])[1]),k) for k in want if k in JC and JC[k][0]=='WRONG'); print('shallowest',deep[:14])
for k in want:
    if k in JC and JC[k][0]!='WRONG': print(k,'first',JC[k][0],JC[k][1][:300],'\n    fine',KC.get(k))
