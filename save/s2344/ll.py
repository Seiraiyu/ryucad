import re,sys
def rd(f):
    r={}
    for l in open(f,errors='replace'):
        if l.startswith('MT'):
            h,d=l.split(' | ');s=h.split()[0]
            r[s]=({m[1]:m[2] for m in re.finditer(r' ([SIU]):(\S+(?: f\d+ h\w+ v\S+ count\S+ check\d+)?)',h)},d.strip())
    return r
a,b=rd(sys.argv[1]),rd(sys.argv[2])
for s in a:
    print(s,a[s][1][:260])
    for o in 'SIU':
        x,y=a[s][0][o],b[s][0][o]
        if x!=y:
            m=re.search(r'v(\S+) count(\S+)',x);g=f' rel {(float(m[1])-float(m[2]))/max(float(m[2]),1e-30):+.3%}' if m else ''
            print('  ',o,re.sub(r' h\w+','',x),g,'->',re.sub(r' h\w+','',y))
