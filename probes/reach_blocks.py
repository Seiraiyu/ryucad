"""Task 7: the round's blocks against sizes read from ryucad's inspect. python3 -I reach_blocks.py <mfg_reach> <bodies>"""
import json, subprocess, sys, tempfile
k = 2.5 * 0.5 ** 0.5
B = {"round-block1.block": [(61.5 - k, 11.5 - k, 10), (82.5 + k, 48.5 + k, 10)], "round-block2.block": [(84.5 + k, 21.5 - k, 10), (47.5 - k, 42.5 + k, 10)]}
bad = 0
for b, pts in B.items():
    rows = [("pocket corner R2.5, 10 down", p, "-z", t, w) for p in pts for t, w in ((3, "reached"), (6, "blocked"))]
    if "2" in b[5:12]:
        rows += [(f"gallery, {d} in", (90 - d, 18, 20), "+x", t, w) for d, t, w in ((10, 3, "reached"), (30, 3, "blocked"), (10, 6, "blocked"), (30, 6, "blocked"))]
    f = tempfile.NamedTemporaryFile("w", suffix=".txt"); f.writelines(f"{p[0]} {p[1]} {p[2]} {d} {t}\n" for _, p, d, t, _ in rows); f.flush()
    r = json.loads(subprocess.run([sys.argv[1], "4", "1024", f"{sys.argv[2]}/{b}.step"], capture_output=True, text=True, env={"REACH_ASK": f.name, "BYTES": "1", "CELL": "0"}).stdout)
    for (what, p, d, t, w), got in zip(rows, r["asked"]): bad += got != w; print(b, what, d, t, "mm want", w, "got", got)
sys.exit(bad)
