"""Task 5: which points a flat end mill reaches on the seeded reach parts, worked out from
the sizes in mfg_parts.py by trying tool positions against plain rectangles. It shares no
code with the probe. python3 -I reach_truth.py > reach.truth.json"""
import json, math
A, INF, TOOLS = 0.1, 1e9, {3: 15, 6: 30}         # allowance; tool diameter: length, mm
def rect_dist(c, r):
    dx = max(r[0] - c[0], 0, c[0] - r[1]); dy = max(r[2] - c[1], 0, c[1] - r[3])
    return math.hypot(dx, dy)
def nearest(p, R, solids, corners=()):
    """Least distance from p to the axis of a tool that touches no solid (0.01 mm steps)."""
    best, n = INF, int((R + 0.7) / 0.01)
    for i in range(-n, n + 1):
        for j in range(-n, n + 1):
            d = math.hypot(i, j) * 0.01
            if d >= best: continue
            c = (p[0] + i * 0.01, p[1] + j * 0.01)
            if any(rect_dist(c, s) < R - 1e-6 for s in solids): continue
            # a rounded corner: inside its square, the disc stays in the arc
            if any((c[0] - x) * sx > 0 and (c[1] - y) * sy > 0 and math.hypot(c[0] - x, c[1] - y) > r - R + 1e-6 for x, y, sx, sy, r in corners if r > R): continue
            best = d
    return best
def frame(x0, x1, y0, y1, X=(0, 40), Y=(0, 40)):
    """The block round an opening."""
    return [(X[0], x0, *Y), (x1, X[1], *Y), (x0, x1, Y[0], y0), (x0, x1, y1, Y[1])]
def verdict(d, depth, tool, L):
    if depth > L + A: return "blocked"          # the holder, 25 mm across, enters no opening here
    return "reached" if d <= tool / 2 + A else "blocked"
bad = {"slot": (7, 13), "under": (4, 16), "deep": 25, "r": 1.5}
good = {"slot": (4, 16), "under": (4, 16), "deep": 8, "r": 2}
def slot_xz(g):
    """The slot's section, seen from y: walls, lips and floor."""
    a, b = g["slot"]; c, d = g["under"]
    return [(0, c, 0, 30), (d, 40, 0, 30), (c, d, 0, 16)] + ([(c, a, 22, 30), (b, d, 22, 30)] if a > c else [])
def row(part, what, g, p, frm, tool):
    R, L = tool / 2, TOOLS[tool]
    if frm == "+z":
        if p[0] < 20:   # the slot, open at both ends in y
            a, b = g["slot"]
            covered = p[2] < 22 and not a <= p[0] <= b
            if p[2] == 22 and a > g["under"][0]: v = "blocked"      # faces down
            else: v = "blocked" if covered and nearest(p, R, [(-9, a, -99, 99), (b, 40, -99, 99)]) > R + A else verdict(nearest(p, R, [(-9, a, -99, 99), (b, 40, -99, 99)]), 30 - p[2], tool, L)
        else:
            r = g["r"]
            cs = [(22 + r, 10 + r, -1, -1, r), (36 - r, 10 + r, 1, -1, r), (22 + r, 30 - r, -1, 1, r), (36 - r, 30 - r, 1, 1, r)]
            v = verdict(nearest(p, R, frame(22, 36, 10, 30), cs), 30 - p[2], tool, L)
    else:               # -y: the tool enters at y = 0
        v = verdict(nearest((p[0], p[2]), R, slot_xz(g)), p[1], tool, L)
    return {"part": part, "what": what, "at": [round(x, 4) for x in p], "from": frm, "tool": tool, "verdict": v}
def corner(r): return 22 + r * (1 - math.sqrt(0.5)), 10 + r * (1 - math.sqrt(0.5))
rows = []
for tool in TOOLS:
    c, k = corner(1.5), corner(2)
    for args in [("reach-bad", "slot floor", bad, (10, 20, 16), "+z"), ("reach-bad", "floor under a lip", bad, (5, 20, 16), "+z"),
                 ("reach-bad", "lip underside", bad, (6, 20, 22), "+z"), ("reach-bad", "lip underside, 20 in", bad, (6, 20, 22), "-y"),
                 ("reach-bad", "lip underside, 5 in", bad, (6, 5, 22), "-y"), ("reach-bad", "wall under a lip, 5 in", bad, (4, 5, 19), "-y"),
                 ("reach-bad", "pocket floor", bad, (29, 20, 5), "+z"),
                 ("reach-bad", "pocket wall", bad, (22, 20, 20), "+z"), ("reach-bad", "pocket corner at z 20", bad, (*c, 20), "+z"),
                 ("reach-bad", "pocket corner at z 8", bad, (*c, 8), "+z"), ("reach-good", "slot floor", good, (5, 20, 16), "+z"),
                 ("reach-good", "pocket floor", good, (29, 20, 22), "+z"), ("reach-good", "pocket corner at z 25", good, (*k, 25), "+z")]:
        rows.append(row(*args, tool))
# Lip undersides (faces at z = 22 over x 4 to 7 and 13 to 16), mm2: from the ends the tool stops short of the sharp
# corner at x = 4. "touch": what a tool can touch. "allow": what comes within the allowance.
areas = {}
for tool, L in TOOLS.items():
    R = tool / 2
    touch = 7 - (4 + R)                          # its top runs along the lip from x = 4 + R
    allow = min(3, touch + math.sqrt((R + A) ** 2 - R ** 2))
    n = min(20, L); m = min(20, L + A)
    areas[tool] = {"touch": round(2 * 2 * n * max(touch, 0), 3), "allow": round(2 * 2 * m * allow + (40 - 2 * m) * 2 * A, 3)}
json.dump({"allowance": A, "holder": 25, "lengths": TOOLS, "rows": rows, "lips_from_top_blocked": [232, 240], "lips_all_directions_reached": areas}, open(1, "w"), indent=1)
