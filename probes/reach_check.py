"""Runs the probe on the seeded parts against reach.truth.json. python3 -I reach_check.py <mfg_reach> <bodies> [threads...]"""
import json, os, subprocess, sys, tempfile
exe, d, here = sys.argv[1], sys.argv[2], os.path.dirname(os.path.abspath(__file__))
T = json.load(open(here + "/reach.truth.json")); bad = 0
for part in ("reach-bad", "reach-good"):
    rows = [r for r in T["rows"] if r["part"] == part]
    f = tempfile.NamedTemporaryFile("w", suffix=".txt"); f.writelines(f"{r['at'][0]} {r['at'][1]} {r['at'][2]} {r['from']} {r['tool']}\n" for r in rows); f.flush()
    outs = [subprocess.run([exe, n, "2048", f"{d}/mfg.{part}.step"], capture_output=True, text=True, env={"REACH_ASK": f.name, "BYTES": "1", "CELL": os.environ.get("CELL", "0.08")}).stdout for n in (sys.argv[3:] or ["4"])]
    r = json.loads(outs[0])
    for t, got in zip(rows, r["asked"]):
        ok = got == t["verdict"]; bad += not ok
        if not ok: print("WRONG" if got != "undecided" else "UNDECIDED", part, t["what"], t["from"], t["tool"], "want", t["verdict"], "got", got)
    print(part, "rows", len(rows), "cell", r["cell"], "open %", r["open_pct"], r["open_wall_curved_floor"], "same bytes" if len(set(outs)) == 1 else "BYTES DIFFER"); bad += len(set(outs)) != 1
    print("  ", r["open_faces"][:3]); print("  ", {k: v for k, v in r["dirs"].items() if k[1] in "zy"})
sys.exit(bad)
