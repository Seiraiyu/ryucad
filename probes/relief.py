"""usage: relief.py <project> <part>: for each bend, does the outline pass each end of its strip, or does material carry on beside it?"""
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
f = ask(sys.argv[1], "flat", sys.argv[2])
segs = [x for l in f["loops"] for g in l["segments"] for x in zip(g["polyline_mm"], g["polyline_mm"][1:])]
def inside(p):
    p = [p[0] + 1.7e-7, p[1] + 2.3e-7]; c = 0
    for (x0, y0), (x1, y1) in segs:
        if (y0 > p[1]) != (y1 > p[1]) and x0 + (p[1] - y0) * (x1 - x0) / (y1 - y0) > p[0]: c += 1
    return c % 2 == 1
for b in f["bend_lines"]:
    a, e = b["from_mm"], b["to_mm"]; n = math.dist(a, e); d = [(e[0]-a[0])/n, (e[1]-a[1])/n]; q = [-d[1], d[0]]; h = b["developed_mm"] / 2
    print(b["bend"][-6:], "length", round(n, 2), "developed", round(2*h, 2), "angle", b["angle_deg"])
    for name, p, s in (("from", a, -1), ("to", e, 1)):
        row = [(k, ["-", "#"][inside([p[0] + s*.05*d[0] + k*h*q[0], p[1] + s*.05*d[1] + k*h*q[1]])]) for k in (-1.4, -1.02, -.9, -.5, 0, .5, .9, 1.02, 1.4)]
        print("  ", name, [round(c, 2) for c in p], "material just past the end, across the strip:", "".join(c for _, c in row))
