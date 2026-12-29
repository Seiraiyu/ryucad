"""usage: flange_profile.py <project> <part>: outer length along each side of each bend, as runs of equal length."""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from check_sheet_metal import *
f = ask(sys.argv[1], "flat", sys.argv[2]); t = ask(sys.argv[1], "sheet", sys.argv[2])["thickness_m"] * 1e3
segs = [x for l in f["loops"] if l["outer"] for g in l["segments"] for x in zip(g["polyline_mm"], g["polyline_mm"][1:])]
for l in f["bend_lines"]:
    a, b = l["from_mm"], l["to_mm"]; n = math.dist(a, b); d = [(b[0]-a[0])/n, (b[1]-a[1])/n]; q = [-d[1], d[0]]; h = l["developed_mm"] / 2
    for side in (1, -1):
        runs = []; N = 400
        for k in range(N):
            s = (k + .5) / N * n; p = [a[j] + s * d[j] + side * h * q[j] for j in (0, 1)]
            hits = [x for x in (ray(p, [side * c for c in q], c1, c2) for c1, c2 in segs) if x is not None and x > 1e-6]
            v = round(min(hits), 2) if hits else None
            if runs and runs[-1][0] == v: runs[-1][2] = s
            else: runs.append([v, s, s])
        print(l["bend"][-6:], "side", side, f"bend {n:.1f} mm:", [(v, f"{x:.1f}-{y:.1f}") for v, x, y in runs][:10])
