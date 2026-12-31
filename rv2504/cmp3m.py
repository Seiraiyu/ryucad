import runpy,sys,io,contextlib,glob,os,collections
with contextlib.redirect_stdout(io.StringIO()): g=runpy.run_path('/tmp/rv2504/cmp3.py')
L,E,D=g['L'],g['E'],g['D']; tot=collections.Counter(); ex=[]
for f in sorted(glob.glob(D+'o3/n3-*.log')):
    k=os.path.basename(f)[3:]; n=L(f); o=L(D+'o2/n2-'+k); m=L(D+'o2/main-'+k) or L(D+'o/main-'+k)
    for i in set(n)&set(m):
        for j,(y,z) in enumerate(zip(n[i][0],m[i][0])):
            t='same' if y==z else ('refused' if E(z) else 'body')+'->'+('refused' if E(y) else 'body')
            t+=' new-only' if i not in o else ''
            tot[t]+=1
            if not t.startswith('same'): ex.append((k,i,j,t,z[:80],y[:80],n[i][1][:200]))
print(dict(tot))
for e in [e for e in ex if 'new-only' in e[3]][:60]: print(e)
