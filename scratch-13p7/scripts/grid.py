import json, resource, math, os, subprocess, sys, time
rows, per = int(sys.argv[1]), int(sys.argv[2])   # rows of hexagons, hexagons in a row
run = lambda *a: subprocess.run(["ryucad", "--no-daemon", *a], capture_output=True, text=True)
os.makedirs("grid-case"); os.chdir("grid-case"); run("init"); run("part", "create", "panel")
order = []
def put(i, j):
    os.makedirs("parts/panel/features", exist_ok=True)
    json.dump({"kind": "ryucad.feature", **j}, open(f"parts/panel/features/{i}.json", "w"), indent=2); order.append(i)
def sketch(i, pts, arcs, z):
    e = {f"p{k}": {"type": "point", "m": [x / 1000, y / 1000]} for k, (x, y) in enumerate(pts)}
    for k in range(len(pts)):
        s, t = f"p{k}", f"p{(k + 1) % len(pts)}"
        if k in arcs:
            e[f"m{k}"] = {"type": "point", "m": [v / 1000 for v in arcs[k]]}
            e[f"s{k}"] = {"type": "arc", "center": f"m{k}", "start": s, "end": t}
        else:
            e[f"s{k}"] = {"type": "line", "start": s, "end": t}
    put(i, {"format": 2, "type": "sketch", "entities": e, "constraints": {},
            "placement": {"origin": ["0 mm", "0 mm", f"{z} mm"], "x": [1, 0, 0], "z": [0, 0, 1]}})
sketch("sk", [(0, 0), (480, 0), (480, 240), (0, 240)], {}, 0)
put("body", {"format": 11, "type": "base_flange", "sketch": "sk", "thickness": "0.8 mm", "radius": "0.8 mm",
             "allowance": {"k_factor": "0.35"}})

a = 5 / math.sqrt(3)   # hexagons 5 mm across flats, 6 mm apart
for r in range(rows):
    cx, cy = 10 + 3 * (r % 2), 10 + 5.2 * r
    sketch(f"h{r}s", [(cx + a * math.sin(math.radians(60 * q)), cy - a * math.cos(math.radians(60 * q))) for q in range(6)], {}, -1)
    put(f"h{r}", {"format": 3, "type": "extrude", "operation": "cut", "sketch": f"h{r}s", "targets": ["body"],
                  "extent": {"type": "blind", "length": "6 mm"}})
    put(f"h{r}p", {"format": 3, "type": "pattern", "form": "linear", "features": [f"h{r}"], "direction": "x",
                   "count": str(per), "spacing": "6 mm", "targets": ["body"]})
p = json.load(open("parts/panel/part.json")); p["features"] = order; json.dump(p, open("parts/panel/part.json", "w"), indent=2)
c = lambda: sum(resource.getrusage(resource.RUSAGE_CHILDREN)[:2])
t, u = time.time(), c(); out = run("rebuild"); print(f"{time.time() - t:.1f} s, {c() - u:.1f} s of CPU, exit {out.returncode}")
