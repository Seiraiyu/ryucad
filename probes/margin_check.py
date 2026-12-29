"""Did the 1 % margin on "clear" hide a wall? Every row again with a 0.1 % margin, against the stored run.
A hidden wall: a thin place from 99 to 100 % of the limit that touches no face pair the stored run reported there.
python3 -I margin_check.py <t dir> <mg dir>"""
import json, sys, os, glob
t, g = sys.argv[1:]; S, rows, hid, near = {}, 0, [], []
for f in glob.glob(t + "/*.a20"):
    for l in open(f): r = json.loads(l); S[os.path.basename(f)[:-4], r["i"], r["limit"]] = r
seen = set()
for f in sorted(glob.glob(g + "/*")):
    n, lim = os.path.basename(f).rsplit(".", 1) if not f.endswith(("0.5", "1.5")) else (os.path.basename(f)[:-4], os.path.basename(f)[-3:])
    for l in open(f):
        r = json.loads(l); k = (n, r["i"], r["limit"]); o = S[k]; seen.add(k)
        for p in r["places"]:
            if p["mm"] < 0.99 * r["limit"]: continue
            same = [q for q in o["places"] if set(q["faces"]) & set(p["faces"])]
            (near if same else hid).append((k, p["mm"], p["area"], p["faces"][:4], p["mid"], o["n"], len(o["places"])))
        if r["open_pct"] > o["open_pct"] + 0.5: print("more undecided", k, o["open_pct"], "->", r["open_pct"], "places", o["n"], "->", r["n"])
print("rows stored", len(S), "rerun", len(seen), "missing", sorted(set(S) - seen))
print("came out clear, 99 to 100 %:", len(hid), "places on rows", len({h[0] for h in hid})); [print("  ", h) for h in hid[:40]]
print("in that range but the stored run had a place on the same face:", len(near)); [print("  ", h) for h in near[:20]]
# Face by face: thin with the small margin, on no place of the stored run. Rows printed short are run again whole.
import subprocess
here = os.path.dirname(os.path.abspath(__file__)); W = os.path.dirname(os.path.dirname(here)); new = []; grew = []; opened = []
for f in sorted(glob.glob(g + "/*")):
    n = os.path.basename(f)[:-4] if f.endswith(("0.5", "1.5")) else os.path.basename(f)[:-2]
    for l in open(f):
        r = json.loads(l); k = (n, r["i"], r["limit"]); o = S[k]
        if o["n"] > len(o["places"]):
            b = f"{W}/bodies/{n}.step"; b = b if os.path.exists(b) else f"{W}/branch/crates/ryustep/tests/corpus/{n}.stp"
            out = subprocess.run([W + "/bin/thickf", "3", "20", str(r["limit"]), b], capture_output=True, text=True, env={"PLACES": "100000"}).stdout
            o = [json.loads(x) for x in out.splitlines()][r["i"]]; print("printed whole again", k, o["n"], len(o["places"]))
        F = lambda x: {a for p in x["places"] for a in p["faces"]}
        if F(r) - F(o): new.append((k, sorted(F(r) - F(o))[:8], o["n"], r["n"]))
        if r["thin_area"] > o["thin_area"] + 0.01: grew.append((k, o["thin_area"], r["thin_area"], round(100 * (r["thin_area"] - o["thin_area"]) / r["area"], 3)))
        if r["open_pct"] > o["open_pct"] + 0.0005: opened.append((k, o["open_pct"], r["open_pct"]))
print("faces thin only with the small margin:", len(new), "rows"); [print("  ", x) for x in new[:30]]
print("thin area grew:", len(grew), "rows (row, mm2 before, after, % of the body)"); [print("  ", x) for x in grew[:40]]
print("more undecided:", len(opened), "rows"); [print("  ", x) for x in opened[:40]]
