import sys
def rd(p):
    d={}
    for l in open(p):
        w=l.split()
        if w and w[0]=='R': d[w[1]]=w[2:]
    return d
a,b=rd(sys.argv[1]),rd(sys.argv[2])
assert a.keys()==b.keys(),(len(a),len(b))
same=tight=wide=dis=errs=0; ta=tb=0; worst=[];gain=[]
for k in a:
    x,y=a[k],b[k]; ta+=float(x[-1]); tb+=float(y[-1])
    if x[:-1]==y[:-1]: same+=1; continue
    if 'err' in (x[0],y[0]): errs+=1; print('ERR',k,x,y); continue
    v,e,w,f=map(float,(x[0],x[1],y[0],y[1]))
    if abs(v-w)>e+f+1e-15: dis+=1; print('DISJOINT',k,x,y)
    if f>e: wide+=1; print('WIDER',k,x,y)
    else: tight+=1; gain.append(e/max(f,1e-30))
    worst.append((float(y[-1])-float(x[-1]),k,x,y))
print(f'answers {len(a)} same {same} tighter {tight} wider {wide} disjoint {dis} err-changed {errs}; ms main {ta:.0f} pr {tb:.0f}')
gain.sort(); print('median gain',gain[len(gain)//2] if gain else None)
for w in sorted(worst,reverse=True)[:4]: print('slowest',w)
