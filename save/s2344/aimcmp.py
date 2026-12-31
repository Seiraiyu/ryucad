import re,glob,collections
D='/tmp/s2344/aim2/'
def rd(g):
    R={};P={}
    for f in glob.glob(D+g):
        for l in open(f,errors='replace'):
            if l.startswith('AIM'):
                k=int(re.match(r'AIM(\d+)',l)[1])
                for m in re.finditer(r' ([SIU]):(\S+)( f\d+ h\w+)?',l): R[k,m[1]]='refused' if m[2]!='OK' else m[3].strip()
            elif l.startswith('PT '): w=l.split(); P[int(w[1]),w[2]]=(int(w[6]),l.strip())
            elif 'panicked' in l: print('PANIC',f,l.strip())
    return R,P
L0,_=rd('LA.out*'); L,PL=rd('LA.list.out*'); N,PN=rd('NA.list.out*'); B,PB=rd('BA.list.out*'); Nr,PNr=rd('NA.rest.out*')
print('layouts old head',len(L0)//3,'listed results',len(L),len(N),len(B),'rest',len(Nr),'rest differing old/new',sum(Nr[k]!=L0[k] for k in Nr if k in L0))
c=collections.Counter(); show=[]
q=lambda R,P,k:'refused' if R[k]=='refused' else ('wrong' if P[k][0] else 'right')
for k in sorted(N):
    t=(q(B,PB,k),q(L,PL,k),q(N,PN,k),'N=L' if N[k]==L[k] else 'N=B' if N[k]==B[k] else 'N NEW'); c[t]+=1
    if N[k]!=L[k] and N[k]!='refused' : show.append((k,t,PN[k][1]))
    if t[2]=='wrong' and N[k]==L[k]: show.append((k,t,PN[k][1]))
print('main | old head | new head | same as'); [print(v,k) for k,v in sorted(c.items())]
[print(*s) for s in show[:60]]
