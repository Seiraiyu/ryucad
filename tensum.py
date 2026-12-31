import re,statistics as st,sys
d={};v=None
for f in sys.argv[1:]:
  for l in open(f,errors='replace'):
    m=re.match(r'== round (\d) (\w+)',l)
    if m: v=m[2]; d.setdefault(v,[]).append([])
    m=re.search(r'TEN (\d) ([\d.]+) ms',l)
    if m: d[v][-1].append(float(m[2]))
for v,r in d.items():
    x=sum(r,[]); print(f"{v}: n {len(x)} median {st.median(x):.0f} best {min(x):.0f} worst {max(x):.0f} over300 {sum(t>300 for t in x)}  per run (median/worst):",' '.join(f"{st.median(q):.0f}/{max(q):.0f}" for q in r if q))
