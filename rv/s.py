def l(f):
    d={}
    for x in open(f):
        t=x.split(' ',5); d[t[1],t[2]]=(float(t[3]),None if t[4]=='none' else float(t[4]),t[5].strip())
    return d
m,n,fi=l('s-main.txt'),l('s-new.txt'),l('s-fine.txt')
ok=[k for k,v in n.items() if v[0]>.3 and v[1] is not None]; low=[k for k in ok if n[k][1]/n[k][0]<.7]
print('tracks',len(ok),'low',len(low),'; of the layouts of low ones, busiest track read/true:')
by={}
for k in ok: by.setdefault(k[0],[]).append(k)
b=[(max(n[k][1] for k in ks)/max(n[k][0] for k in ks),s) for s,ks in by.items()]; b.sort(); print('busiest section per layout: min %.2f 1%% %.2f 5%% %.2f med %.2f'%(b[0][0],b[len(b)//100][0],b[len(b)//20][0],b[len(b)//2][0]))
print('main within 20%, new under 80%:')
for k in ok:
    v=n[k]; a=m[k][1]
    if a and abs(a/v[0]-1)<.2 and v[1]/v[0]<.8: print(' ',k,'true',v[0],'new',v[1],'main',a,'fine',fi.get(k,('-',))[0],v[2][:330])
print('low, worst first; true, at a finer mesh, new, main')
for k in sorted(low,key=lambda k:n[k][1]/n[k][0])[:25]: print('  %.2f'%(n[k][1]/n[k][0]),k,n[k][0],fi.get(k,('-',))[0],n[k][1],m[k][1],n[k][2][:330])
low_lay=sorted({k[0] for k in low}); print('layouts',len(low_lay)); print('low per track count',{c:sum(n[k][2].count(';')==c for k in low) for c in range(4)})
