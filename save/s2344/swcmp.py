import glob,re,collections
R={}
for v in 'BL':
    for f in glob.glob(f'/tmp/s2344/sw-{v}-*'):
        for l in open(f):
            k=l.split(' | ')[0]; R.setdefault(k,{})[v]=[x.split(' ',2)[-1] if 0 else x for x in l.rstrip().split(' | ')[1:]]
c=collections.Counter()
for k,d in sorted(R.items()):
    if len(d)<2: c['one side']+=1; continue
    for n,b,l in zip(('alone','big','both','other'),d['B'],d['L']):
        kb,kl='ERR' in b,'ERR' in l
        t='same' if b==l else 'both ok, differ' if not kb and not kl else 'refused->built' if kb and not kl else 'built->refused' if kl and not kb else 'both refused, other reason'
        c[n,t]+=1
        if t!='same' : print(k,n,t,'|',b,'|',l,'|| big',d['B'][1]) if n!='alone' or t=='both ok, differ' else None
for x in sorted(c.items(),key=str): print(x)
