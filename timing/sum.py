import sys,statistics as st
from collections import defaultdict
T=defaultdict(lambda: defaultdict(list)); H=defaultdict(lambda: defaultdict(set)); vs=['main','f2355','f2583']; order=[]
for l in open(sys.argv[1]):
    r,v,case,ms,_,h=l.split(); T[case][v].append(float(ms)); H[case][v].add(h)
    if case not in order: order.append(case)
print(f'{"case":22}'+''.join(f'{v+" least":>14}{"median":>10}' for v in vs)+'   #2355/main  #2583/main (medians)  same bodies')
for c in order:
    m={v:st.median(T[c][v]) for v in vs}
    print(f'{c:22}'+''.join(f'{min(T[c][v]):14.3f}{m[v]:10.3f}' for v in vs)+f'   {m["f2355"]/m["main"]:.3f}  {m["f2583"]/m["main"]:.3f}   {len(set.union(*H[c].values()))==1}  rounds {[len(T[c][v]) for v in vs]}')
