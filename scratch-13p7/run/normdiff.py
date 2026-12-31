# normdiff.py <old dir> <new dir>: byhand's outputs, line by line; allowed: unsupported->face_unmeshed, and mass/off numbers within 1e-5 mm3
import re,sys
M=re.compile(r'mass ([-\d.e+]+) off ([-+\d.e]+) mm3')
for f in "k2351 k2352 k2353 moved near needle refused offaxis.n seed1819 steep".split():
    a,b=[open(f"{d}/{f}").read().replace('measure_failed:unsupported','measure_failed:face_unmeshed').splitlines() for d in sys.argv[1:3]]
    other=0; worst=0; moved=0; bigger=0
    if len(a)!=len(b): print(f,"LINE COUNT",len(a),len(b))
    for x,y in zip(a,b):
        if x==y: continue
        p,q=M.search(x),M.search(y)
        if p and q and M.sub('',x)==M.sub('',y):
            d=abs(float(p[2])-float(q[2])); worst=max(worst,d); moved+=1; bigger+=abs(float(q[2]))>abs(float(p[2]))
        else: other+=1; print(f,"OTHER\n ",x[:400],"\n ",y[:400])
    print(f"{f}: {len(a)} lines, {moved} masses moved (largest {worst:.2g} mm3), {other} other")
