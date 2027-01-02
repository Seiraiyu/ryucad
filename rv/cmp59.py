import collections
def load(f):
    d={}
    for l in open(f):
        t=l.split()
        if len(t)==6 and t[0]=='L': d[int(t[1])]=t[2:]
    return d
C=collections.Counter(); K=collections.Counter(); ex=[]; T=[0,0]
def short(x): return x if x[:1].isupper() or x[:2]=='ok' else 'hit'
for s in '123':
    a,b=load(f'o/main-{s}/out.txt'),load(f'o/new-{s}/out.txt'); ks=sorted(a.keys()&b.keys()); print(s,'main',len(a),'new',len(b),'both',len(ks))
    for k in ks:
        x,y=a[k],b[k]; T[0]+=int(x[3]); T[1]+=int(y[3]); C[('trace same' if x[2]==y[2] else 'trace DIFFERS '+x[1].split(',')[-1]+' -> '+y[1].split(',')[-1])]+=1
        X,Y=x[1].split(','),y[1].split(',')
        for i,c in enumerate(['2k','20k','100k','400k']):
            w='same '+short(X[i]) if X[i]==Y[i] else 'DIFFERS '+short(X[i])+' -> '+short(Y[i])
            K[(c,w)]+=1
            if X[i]!=Y[i]: ex.append((k,c,x[0],X[i],Y[i]))
for d in (C,K):
    for k,v in sorted(d.items(),key=str): print(v,k)
print('ms',T); tor=[e for e in ex if 'torus' in e[2]]; print(len(tor),'of a torus wall differ'); [print(e) for e in tor[:20]+ex[:30]]
