import glob,collections,sys,re
A,B=sys.argv[1:3]
def rd(v):
    R={}
    for f in glob.glob('out2/*/sph/'+v+' *'):
        for l in open(f,errors='replace'):
            if l.startswith('RES '):
                w=l.split(); i=next(j for j,x in enumerate(w) if x in list('SIU') and w[j-1].startswith('part')); R[' '.join(w[1:i]),w[i]]=(w[i+1],w[i+2])
    return R
a,b=rd(A),rd(B); bare={'sphere':'1','cyl':'3','torus':'1','cone':'2'}; c=collections.Counter()
for k in a:
    if k in b and a[k][0]=='ok' and b[k][0]!='ok':
        s=re.match('[a-z]+',k[0])[0]; d=float(re.search(r' d(\S+)',k[0])[1]); f=a[k][1]
        whole=(k[1]=='I' and f=='6') or (k[1]=='U' and f==bare[s]); 
        c['no cut made (whole box / bare solid): wrong' if whole and d>0 else 'LOOK',d if not whole else 'd %g..'%d]+=1
        if not whole: print(k,a[k],b[k])
for x in sorted(c.items(),key=str): print(x)
