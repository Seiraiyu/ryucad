def l(f):
    d={}
    for x in open(f):
        t=x.split(' ',5); d[t[1],t[2]]=(float(t[3]),None if t[4]=='none' else float(t[4]),t[5].strip())
    return d
m,n=l('s-main.txt'),l('s-new.txt')
sd=lambda k:int(k[0])
for name,f in [('random 50000+',lambda k:sd(k)>=50000),('chosen low',lambda k:sd(k)<50000)]:
    for b,d in [('main',m),('new',n)]:
        r=sorted((v[1]/v[0],k) for k,v in d.items() if f(k) and v[0]>.3 and v[1] is not None)
        q=[x[0] for x in r]; 
        print(name,b,len(q),'of',sum(1 for k,v in d.items() if f(k) and v[0]>.3),'min %.2f 5%% %.2f med %.2f 95%% %.2f max %.2f'%(q[0],q[len(q)//20],q[len(q)//2],q[-len(q)//20],q[-1]),'under .7:',sum(x<.7 for x in q),'over 1.5:',sum(x>1.5 for x in q))
print('worst new, with main')
for r,k in sorted((v[1]/v[0],k) for k,v in n.items() if v[0]>.3)[:14]: print('%.2f'%r,k,'true',n[k][0],'new',n[k][1],'main',m[k][1],n[k][2][:300])
print('main within 20%, new under 80%')
for k,v in n.items():
    if v[0]>.3 and m[k][1] and abs(m[k][1]/v[0]-1)<.2 and v[1]/v[0]<.8: print(k,v[0],v[1],m[k][1],v[2][:300])
