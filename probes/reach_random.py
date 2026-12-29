"""Seeded random points on the reach parts, judged by reach_truth.py's arithmetic and by the probe.
python3 -I reach_random.py <mfg_reach> <bodies> [points a part]"""
import json, math, os, random, subprocess, sys, tempfile, multiprocessing as mp
here = os.path.dirname(os.path.abspath(__file__))
src = open(here + "/reach_truth.py").read()
T = {}; exec(src[:src.index("rows = []")], T)
frame, slot_xz, TOOLS, A = T["frame"], T["slot_xz"], T["TOOLS"], T["A"]
def near(p, R, solids, corners=()):
    """reach_truth.nearest, but trying centres on whole 0.01 mm positions: a tool as wide as its gap fits on one line only."""
    n = int((R + 0.2) / 0.01) + 1; x0, y0 = round(p[0] * 100), round(p[1] * 100); best = T["INF"]
    for i in range(-n, n + 1):
        x = (x0 + i) / 100
        for j in range(-n, n + 1):
            y = (y0 + j) / 100; d = math.hypot(x - p[0], y - p[1])
            if d >= best: continue
            if any(T["rect_dist"]((x, y), s) < R - 1e-6 for s in solids): continue
            if any((x - a) * sx > 0 and (y - b) * sy > 0 and math.hypot(x - a, y - b) > r - R + 1e-6 for a, b, sx, sy, r in corners if r > R): continue
            best = d
    return best
def job(a):
    part, tool, frm, what, p = a; g = T["bad"] if part == "reach-bad" else T["good"]; R = tool / 2
    if frm == "+z":
        if p[0] < 20: a, b = g["slot"]; d = near(p, R, [(-9, a, -99, 99), (b, 40, -99, 99)])
        else:
            r = g["r"]; cs = [(22 + r, 10 + r, -1, -1, r), (36 - r, 10 + r, 1, -1, r), (22 + r, 30 - r, -1, 1, r), (36 - r, 30 - r, 1, 1, r)]
            d = near(p, R, frame(22, 36, 10, 30), cs)
        depth = 30 - p[2]
    else: d = near((p[0], p[2]), R, slot_xz(g)); depth = p[1] if frm == "-y" else 40 - p[1]
    L = TOOLS[tool]
    if depth > L + A + 1e-6 or d > R + A + 0.015: return "blocked"
    if depth <= L - 1e-6 and d <= R + 0.012: return "reached"
    return "either"
def points(part, n, rnd):
    g = T["bad"] if part == "reach-bad" else T["good"]; r, z0 = g["r"], 30 - g["deep"]; (a, b), (c, e) = g["slot"], g["under"]; out = []
    u = rnd.uniform
    while len(out) < n:
        k = rnd.randrange(6)
        # off every edge, so one face answers
        if k == 0: q = ("pocket floor", (u(22.1, 35.9), u(10.1, 29.9), z0), "+z")
        elif k == 1: q = ("pocket wall", (22, u(10 + r, 30 - r), u(z0 + .1, 29.9)), "+z")
        elif k == 2: q = ("pocket wall", (u(22 + r, 36 - r), 10, u(z0 + .1, 29.9)), "+z")
        elif k == 3: q = ("slot floor", (u(c + .1, e - .1), u(.1, 39.9), 16), rnd.choice(["+z", "-y", "+y"]))
        elif k == 4: q = ("wall under", (c, u(.1, 39.9), u(16.1, 21.9)), rnd.choice(["+z", "-y", "+y"]))
        else: q = ("slot side", (a, u(.1, 39.9), u(22.1, 29.9)), rnd.choice(["+z", "-y", "+y"]))
        if k == 0 and (q[1][0] < 22 + r + .1 or q[1][0] > 36 - r - .1) and (q[1][1] < 10 + r + .1 or q[1][1] > 30 - r - .1): continue
        # The sound part's slot is open above: its plain walls run on past z 22.
        out.append((part, rnd.choice([3, 6]), q[2], q[0], q[1]))
    return out
if __name__ == "__main__":
    n = int(sys.argv[3]) if len(sys.argv) > 3 else 200; rnd = random.Random(int(os.environ.get('SEED', '1'))); bad = 0; tally = {}
    for part in ("reach-bad", "reach-good"):
        P = points(part, n, rnd)
        with mp.Pool(4) as pool: want = pool.map(job, P)
        f = tempfile.NamedTemporaryFile("w", suffix=".txt"); f.writelines(f"{p[0]} {p[1]} {p[2]} {frm} {t}\n" for _, t, frm, _, p in P); f.flush()
        r = json.loads(subprocess.run([sys.argv[1], "4", "1024", f"{sys.argv[2]}/mfg.{part}.step"], capture_output=True, text=True, env={"REACH_ASK": f.name, "BYTES": "1", "CELL": "0"}).stdout)
        for q, w, got in zip(P, want, r["asked"]):
            tally[w, got] = tally.get((w, got), 0) + 1
            if w != "either" and got not in (w, "undecided"): bad += 1; print("WRONG", q, "want", w, "got", got)
    print({f"{a} -> {b}": c for (a, b), c in sorted(tally.items())}, "wrong", bad); sys.exit(bad > 0)
