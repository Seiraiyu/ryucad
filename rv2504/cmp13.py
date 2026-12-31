import glob,re,collections,os
D='/tmp/rv2504/o2/'
def L(p):
    d={}
    for l in open(p):
        if re.match(r'RV\w* ',l) and ' | ' in l:
            k,_,v=l.strip().partition(' | ')
            for i,x in enumerate(v.split(' | ')): d[(k.split(' ## ')[0],i)]=x
    return d
def cls(x):
    return 'ERR' if 'ERR' in x or 'Err' in x or 'refus' in x.lower() else 'ok'
tot=collections.Counter()
for f in sorted(glob.glob(D+'b13-*.log')):
    n=os.path.basename(f)[4:]; a=L(f)
    try: b=L(D+'p13-'+n)
    except FileNotFoundError: print(n,'no pick log'); continue
    c=collections.Counter(); ex=[]
    for k in a.keys()&b.keys():
        x,y=a[k],b[k]
        if x==y: t='same'
        elif cls(x)=='ok' and cls(y)=='ERR': t='newly refused'
        elif cls(x)=='ERR' and cls(y)=='ok': t='newly built'
        elif cls(x)=='ERR': t='other refusal'
        else: t='different body'
        c[t]+=1
        if t not in('same','other refusal'): ex.append((t,k,x[:90],y[:90]))
    print(n,len(a),len(b),dict(c)); tot+=c
    for e in ex[:2]: print('   ',e)
print(dict(tot))
