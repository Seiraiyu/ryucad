"""The fixed probe at 10, 20 and 30 degrees and on 1 and 8 threads, against the first run. python3 -I angles_check.py <t> <t2>"""
import json, sys, os, glob
t, u = sys.argv[1:]
rd = lambda f: [json.loads(l) for l in open(f)]
for a in ("a10", "a20", "a30"):
    n = d = 0
    for f in sorted(glob.glob(f"{t}/*.{a}")):
        A, B = rd(f), rd(f"{u}/{os.path.basename(f)}")
        assert len(A) == len(B) and A, f
        for x, y in zip(A, B):
            n += 1
            c = [(q, x[q], y[q]) for q in ("n", "thin_area", "open_pct") if x[q] != y[q]]
            m = max([abs(p["mm"] - q["mm"]) for p, q in zip(x["places"], y["places"])], default=0)
            if m > 1e-4: c.append(("mm moved", m))
            if c: d += 1; print(a, x["body"], x["i"], x["limit"], c)
    print(a, "rows", n, "changed", d)
b = sorted(glob.glob(u + "/*.m1")); print("bytes, 1 and 8 threads:", len(b), "files, differ:", [f for f in b if open(f).read() != open(f[:-1] + "8").read()])
