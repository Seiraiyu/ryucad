import re
bad=lambda l:[o for o,p in (('I',r' I:OK f0 '),('S',r' S:OK f2 ')) if re.search(p,l)]
rd=lambda v:{l.split()[0]:l for l in open(f'/tmp/s2344/tiny-{v}') if 'common/box' in l}
b,d=rd('tB'),rd('tA'); n=0
for k in d:
    c=float(d[k].split('common/box ')[1]); new=[o for o in bad(d[k]) if o not in bad(b[k])]
    if new: print('LOST?',k,new,c)
    if d[k].split('|')[0]!=b[k].split('|')[0]:
        n+=1; m=re.search(r' I:OK f\d+ c(\d+) v([\d.naif]+) h',d[k])
        if re.search(r' c[1-9]\d* ',d[k]) or 'mesh[ ' in d[k] or (m and c>1e-3 and not .97<float(m[2])<1.03): print('ODD',d[k][:330].strip())
print(len(d),'changed cases',n,'meshfaulty',sum('mesh[ ' in l for l in b.values()),sum('mesh[ ' in l for l in d.values()),'lost on main',sum(bool(bad(l)) for l in b.values()))
