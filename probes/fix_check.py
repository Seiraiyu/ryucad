"""The probe with its mesh corners' tolerance counted, against the stored run: does any verdict change?
python3 -I fix_check.py <t dir> <fx dir>"""
import json, sys, os, glob
t, g = sys.argv[1:]; S = {}
for f in glob.glob(t + "/*.a20"):
    for l in open(f): r = json.loads(l); S[os.path.basename(f)[:-4], r["i"], r["limit"]] = r
same = 0; seen = set()
for f in sorted(glob.glob(g + "/*")):
    n = os.path.basename(f); n = n[:-4] if n.endswith(("0.5", "1.5")) else n[:-2]
    for l in open(f):
        r = json.loads(l); k = (n, r["i"], r["limit"]); o = S[k]; seen.add(k)
        d = [(q, o[q], r[q]) for q in ("n", "thin_area", "open_pct") if o[q] != r[q]]
        full = len(o["places"]) == o["n"]
        F = lambda x: {a for p in x["places"] for a in p["faces"]}
        if full and F(o) != F(r): d.append(("faces lost", sorted(F(o) - F(r)), "gained", sorted(F(r) - F(o))))
        if r["places"] and o["places"]:
            m = max(abs(a["mm"] - b["mm"]) for a, b in zip(o["places"], r["places"]))
            if m > 1e-4 and o["n"] == r["n"]: d.append(("value moved mm", round(m, 5)))
        if d: print(k, d)
        else: same += 1
print("rows", len(seen), "same verdicts", same, "missing", sorted(set(S) - seen))
