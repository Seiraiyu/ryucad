import glob,os,sys
old={};new={}
def rd(f,d):
    for l in open(f):
        if l.startswith('SPH'):
            n,r=l[4:].split('|'); d[n.strip()]=dict((x.split(':')[0],x.split(':')[1]) for x in r.split())
for f in glob.glob('sph-*'): rd(f,old)
for f in glob.glob(sys.argv[1]+'/*'): rd(f,new)
import re,collections
to,tn=collections.Counter(),collections.Counter()
for n in sorted(new):
    print(n,'; '.join(f"{d}: {old[n][d]} -> {new[n][d]}" for d in new[n] if old[n][d]!=new[n][d]))
    for d in new[n]:
        for t,x in((to,old),(tn,new)):
            for e in x[n][d].split(','):
                k,v=re.match(r'([A-Za-z]+)(\d+)',e).groups(); t[k]+=int(v)
print(dict(to),dict(tn))
