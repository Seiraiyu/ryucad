"""python3 turns.py <out folder> B N M: bodies with a spline edge that doubles back, by kernel, and what each fix did to them."""
import sys, os, collections
out, ks = sys.argv[1], sys.argv[2:]
rows = {k: {} for k in ks}
for d, _, fs in os.walk(out, followlinks=True):
    if os.path.basename(d) != "tb": continue
    for f in fs:
        k, item = f.split("-", 1)
        for l in open(os.path.join(d, f)):
            w = l.split(); rows[k][(item, w[1], w[2])] = w[3]
for k in ks: print(k, len(rows[k]))
for a, b in zip(ks, ks[1:]):
    print(a, "->", b, "gone", len(rows[a].keys() - rows[b].keys()), "new", len(rows[b].keys() - rows[a].keys()), "kept, other bytes", sum(rows[a][x] != rows[b][x] for x in rows[a].keys() & rows[b].keys()))
    print("  new by set", dict(collections.Counter(x[0].split("_")[0] for x in rows[b].keys() - rows[a].keys())))
for x in sorted(rows[ks[-1]].keys()): print(ks[-1], *x)
