"""Task 3: every body at each limit against its own self-intersection check, in CPU time on one thread.
thick_table.py <t dir> <base.jsonl> <out.json>"""
import json, sys, glob, os, collections
t, base, out = sys.argv[1:]
B = collections.defaultdict(list)
for l in open(base):
    r = json.loads(l); B[r["body"]].append(r)
def rd(f): return [json.loads(l) for l in open(f)] if os.path.exists(f) else []
group = lambda b: "seeded" if b.startswith("mfg.") else "round" if b.startswith("round") else "nist" if b.startswith("nist") else "corpus"
rows, tot = [], collections.defaultdict(lambda: [0, 0, 0, 0, 0, 0])
for f in sorted(glob.glob(t + "/*.a20")):
    n = os.path.basename(f)[:-4]
    at = {a: {(r["i"], r["limit"]): r for r in rd(f"{t}/{n}.{a}")} for a in ("a10", "a20", "a30")}
    same = open(f"{t}/{n}.m1").read() == open(f"{t}/{n}.m8").read() if os.path.exists(f"{t}/{n}.m8") else None
    if not at["a20"]: print("NO ROWS", n)
    for (i, lim), r in sorted(at["a20"].items()):
        b = next((x for x in B.get(r["body"], []) if x["i"] == i), None)
        ck = b and b.get("check_cpu")
        n3 = {a: at[a].get((i, lim), {}).get("n") for a in at}
        mm = {a: sorted(round(p["mm"], 3) for p in at[a].get((i, lim), {}).get("places", []))[:3] for a in at}
        rows.append(dict(body=r["body"], i=i, group=group(n), limit=lim, n=r["n"], least=mm["a20"], open_pct=r["open_pct"], cpu=r["cpu"], check_cpu=ck, capped=r["capped"], same_bytes=same, n10=n3["a10"], n30=n3["a30"], least10=mm["a10"], least30=mm["a30"], open10=at["a10"].get((i, lim), {}).get("open_pct"), open30=at["a30"].get((i, lim), {}).get("open_pct")))
        g = tot[group(n), lim]; g[0] += 1; g[1] += r["open_pct"] <= 5; g[2] += r["open_pct"] == 0
        if ck is not None: g[3] += 1; g[4] += r["cpu"] <= ck
        g[5] = max(g[5], r["open_pct"])
json.dump(rows, open(out, "w"), indent=0)
print("group limit bodies open<=5% open=0 timed no-slower worst-open%")
for k, g in sorted(tot.items()): print(*k, *g)
print("different bytes:", sorted({r["body"] for r in rows if r["same_bytes"] is False}), "not compared:", sorted({r["body"] for r in rows if r["same_bytes"] is None}))
print("places change with the angle:")
for r in rows:
    if (r["n10"], r["n30"]) != (r["n"], r["n"]): print(" ", r["body"], r["limit"], "n at 10/20/30:", r["n10"], r["n"], r["n30"], "least", r["least10"][:1], r["least"][:1], r["least30"][:1])
