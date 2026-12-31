import re,glob,collections
src=open('/tmp/s2344/aimcmp.py').read().split("c=collections")[0]; exec(src)
def j(v):
    J={}
    for f in glob.glob(D+'w/'+v+'.*'):
        for l in open(f,errors='replace'):
            if 'panicked' in l: print('PANIC',f,l[:200])
            m=re.match(r'MESH (\d+) (\w): vol \S+ meshfaults \d+ agrees with the formulas at (\d+), against at (\d+), too near (\d+)',l)
            if m: J[int(m[1]),m[2]]=[int(x) for x in m.groups()[2:]]+[l]
            m=re.match(r'PT (\d+) (\w) good (\d+) wrong (\d+) unsure (\d+) faults (\d+)',l)
            if m: J[int(m[1]),m[2]]+=[int(m[4]),int(m[6]),l.strip()]
            if 'NOMESH' in l: w=l.split(); J[int(w[1]),w[2]]='nomesh'
    return J
b,n=j('BAW'),j('NAW')
def v(J,R,k):
    if R[k]=='refused': return 'refused'
    x=J.get(k)
    if x is None: return 'MISSING'
    if x=='nomesh': return 'nomesh'
    mb_good_or_bad=x[1]; ok=x[0]; pw=x[4]; mf=int(re.search(r'meshfaults (\d+)',x[3])[1])
    # x[0]: pib wrong, mesh says fine; x[1]: mesh against the formula (at a pib-wrong point, or alone); x[2] too near
    if pw and x[1]: return 'WRONG both'
    if pw==0 and x[1]==0 and x[2]==0: return 'right both'+(' (meshfault)' if mf else '')
    return f'LOOK pib-wrong {"y" if pw else "n"} mesh-against {"y" if x[1] else "n"} near-only {"y" if x[2]==pw and pw else "n"}'
c=collections.Counter(); L_=[]
for k in sorted(N):
    if N[k]==B[k]: continue
    t=(v(b,B,k),v(n,N,k)); c[t]+=1
    if 'LOOK' in ''.join(t) or 'WRONG' in t[1] or 'nomesh' in t or 'MISS' in ''.join(t) or 'meshf' in ''.join(t): L_.append((k,t,(b.get(k) or [0]*6)[-1] if B[k]!='refused' else '',(n.get(k) or [0]*6)[-1] if N[k]!='refused' else ''))
for x,y in sorted(c.items(),key=lambda z:-z[1]): print(y,x)
for x in L_[:40]: print(*[str(z)[:230] for z in x])
