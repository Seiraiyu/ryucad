import re,glob,os,collections
D='/tmp/rv2504/o2/'
def L(p):
    d={}
    for l in open(p):
        if l.startswith('RV near') and ' | ' in l:
            h,_,info=l.strip().partition(' ## '); q=h.split(' | '); d[q[0]]=(q[1:],info)
    return d
off=collections.Counter(); rows=[]
for k in 'sphere cyl cone fru tor'.split():
    a,b=L(D+f'b13-near-{k}.log'),L(D+f'p13-near-{k}.log'); n=L(D+f'n2-near-{k}.log') if os.path.exists(D+f'n2-near-{k}.log') else {}
    for key in a.keys()&b.keys():
        for x,y,i in zip(a[key][0],b[key][0],range(3)):
            if ' ok ' in x and 'ERR' in y:
                m=re.search(r'off (\S+) back (\S+)',a[key][1]); o=float(m[1])
                z=n[key][0][i] if key in n else '?'
                rows.append((abs(o),o,key,x[:28],z[:34],a[key][1][:110]))
rows.sort()
for r in rows[:6]+rows[len(rows)//2:len(rows)//2+4]+rows[-12:]: print(r)
b=collections.Counter()
for r in rows:
    o=r[0]; e='<10nm' if o<1e-8 else '<100nm' if o<1e-7 else '<1um' if o<1e-6 else '>1um'
    b[(e, r[3].split()[0],'empty' if 'f0' in r[3] else 'body', 'main:'+('ERR' if 'ERR' in r[4] else 'none' if r[4]=='?' else 'same' if r[4][:28]==r[3] else 'other'))]+=1
for k,v in sorted(b.items()): print(v,k)
