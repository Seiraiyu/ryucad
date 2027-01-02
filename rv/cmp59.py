import sys,collections
def load(f):
    d={}
    for l in open(f):
        t=l.split()
        if len(t)==6 and t[0]=='L': d[int(t[1])]=t[2:]
    return d
C=collections.Counter(); T=[0,0]; ex=[]; slow=[]
for s in '123':
    a,b=load(f'o/main-{s}/out.txt'),load(f'o/new-{s}/out.txt'); ks=sorted(a.keys()&b.keys()); print(s,'main',len(a),'new',len(b),'both',len(ks))
    for k in ks:
        x,y=a[k],b[k]; T[0]+=int(x[3]); T[1]+=int(y[3]); same=x[2]==y[2]
        C[('same' if same else 'DIFFERS',x[1] if same else x[1]+' -> '+y[1])]+=1
        if not same: ex.append((k,x,y))
        slow.append((int(x[3]),int(y[3]),k,x[0],x[1]))
for k,v in sorted(C.items(),key=lambda e:-e[1]): print(v,*k)
print('ms main',T[0],'new',T[1]); [print(e) for e in ex[:40]]; print('slowest on main'); [print(e) for e in sorted(slow,reverse=True)[:8]]; print('slowest here'); [print(e) for e in sorted(slow,key=lambda e:-e[1])[:8]]; print('slower here'); [print(e) for e in sorted(slow,key=lambda e:e[0]-e[1])[:5]]
