import glob,re
def L(w):
    d={}
    for f in glob.glob(f'/tmp/rv2584/o/{w}-*.log'):
        for l in open(f):
            if l.startswith('RVE '):
                k,r=l.split(' | ',1); d[k]=r.strip()
            elif l.startswith('RVEND') or 'panicked' in l: print(w,l.strip()[:150])
    return d
a,b=L('main'),L('new'); c=set(a)&set(b); print(len(a),len(b),'common',len(c))
same=t=w=0; W=[]; X=[]; tm=tn=0; slow=[]; err=[]
R=re.compile(r'^(\S+) (\S+) (\S+) (\S+) \| .* t (\S+) \|')
for k in c:
    x,y=R.match(a[k]),R.match(b[k])
    if not x or not y:
        if a[k].split(' |')[0]!=b[k].split(' |')[0]: err.append((k,a[k][:200],b[k][:200]))
        else: same+=1
        continue
    x=[float(v) for v in x.groups()]; y=[float(v) for v in y.groups()]; tm+=x[4]; tn+=y[4]; slow.append((y[4],x[4],k,b[k][-90:]))
    for i in (0,2):
        if x[i:i+2]==y[i:i+2]: same+=1
        else:
            if abs(x[i]-y[i])>x[i+1]+y[i+1]+3e-8: X.append((k,a[k],b[k]))
            if y[i+1]<=x[i+1]: t+=1
            else: w+=1; W.append((k,x[i:i+2],y[i:i+2],b[k][-80:]))
print('same',same,'tighter',t,'wider',w,'apart',len(X),'err change',len(err),'time',tm,tn)
print(W[:6]); print(X[:3]); print(err[:5]); print(sorted(slow,reverse=True)[:5])
print('bad main',sum('MISSED' in v or 'POINTS' in v for v in a.values()),'new',[ (k,v) for k,v in b.items() if 'MISSED' in v or 'POINTS' in v][:5])
print('edges',sum('Edge(' in b[k] for k in c),'faces',sum('Face(' in b[k] for k in c),'refused new',sum(v.startswith('ERR') for v in b.values()),'main',sum(v.startswith('ERR') for v in a.values()))
