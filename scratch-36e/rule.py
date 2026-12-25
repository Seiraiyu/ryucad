# 36.E's length rule (coxswain, 2026-12-25): per body, |dv| and |dh| <= sum over its
# certified tangent ends of each curve's distance from main's touch (or main's unsure
# stretch's far end) to the shared point, the band half-width where main made no touch,
# plus 1e-9 relative; uncertain may only fall; the same bodies drawn.
import sys
from collections import defaultdict
bound=defaultdict(float); pairs=defaultdict(int)
for l in open('bounds.txt'):
    b,da,ka,db,kb,band=l.split()
    bound[int(b)]+=float(da)+float(db); pairs[int(b)]+=1
def load(p):
    r={}
    for l in open(p):
        i,n,v,h,u=l.split(); r[int(i)]=(int(n),float(v),float(h),float(u))
    return r
a,b=load('race-main.txt'),load('race-36e-2.txt')
assert set(a)==set(b)
rows=[];faults=[]
for i in sorted(a):
    n0,v0,h0,u0=a[i]; n1,v1,h1,u1=b[i]
    dv,dh=v1-v0,h1-h0
    B=bound[i]+1e-9*(v0+h0)
    ok=abs(dv)<=B and abs(dh)<=B and u1<=u0
    if abs(dv)>1e-9*(v0+h0) or abs(dh)>1e-9*(v0+h0) or u1!=u0:
        rows.append((i,pairs[i],dv,dh,B,u0,u1,ok))
    if not ok: faults.append(i)
print(f"bodies {len(a)}, changed {len(rows)}, faults {faults}")
print("| Body | Tangent ends | Δ visible | Δ hidden | Bound | Uncertain main | Uncertain now |")
print("|---:|---:|---:|---:|---:|---:|---:|")
for i,n,dv,dh,B,u0,u1,ok in rows:
    print(f"| {i} | {n} | {dv:+.3e} | {dh:+.3e} | {B:.3e} | {u0:.3e} | {u1:.3e} |")
