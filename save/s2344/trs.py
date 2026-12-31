import sys,re,collections
T=collections.Counter()
for f in sys.argv[1:]:
    ev=[];case=''
    for l in open(f):
        if l.startswith('CASE'): case=l;ev=[]
        elif l.startswith(('DROPCUT','SHORT','BESIDE','DANGLE')): ev.append(l.split()[0])
        elif l.startswith(('NONMAN','BAD','GOOD')):
            T[(l.split()[0], case.split(' d')[1].split()[0], case.split()[-1], ','.join(sorted(set(ev))))]+=1
for k,v in sorted(T.items(), key=lambda x:(x[0][0],float(x[0][1]))): print(v,*k)
