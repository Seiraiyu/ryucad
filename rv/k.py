def l(f):
    d={}
    for x in open(f):
        t=x.split(' ',5); d[t[1],t[2]]=(float(t[3]),int(t[4][1:]),t[5])
    return d
m,n=l('k-main.txt'),l('k-new.txt'); print(len(m),len(n))
bad={k for k in n if n[k][0]<.999}; over={k for k in n if n[k][0]>1.001}
print('new low',len(bad),'high',len(over),'; of main right:',len([k for k in bad if k in m and m[k][0]>.999]),'of',len(m), 'missing on new',len(m.keys()-n.keys()))
import collections
b=sorted((n[k][0],)+k+n[k][1:] for k in bad if k in m)
for x in b[:10]: print(x)
q=sorted((n[k][0],)+k+n[k][1:] for k in bad)
r=collections.Counter()
for k in n:
    sp=int(n[k][2].split()[0][5:]); z='spans<w/2' if sp<n[k][1]/2 else '<w' if sp<n[k][1] else '<2w' if sp<2*n[k][1] else '>=2w'; r[z,'bad' if k in bad else 'ok']+=1
print(sorted(r.items()))
for x in [x for x in q if int(x[4].split()[0][5:])>=x[3]][:6]: print(x)
