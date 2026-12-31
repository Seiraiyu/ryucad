import json, resource, os, subprocess, sys, time
n, angle, r, w, h, H, R = int(sys.argv[1]), sys.argv[2], *map(float, sys.argv[3:8])   # forms, ramp angle in degrees, corner radius, width, length, height, bend radius in mm
run = lambda *a: subprocess.run(["ryucad", "--no-daemon", *a], capture_output=True, text=True)
os.makedirs("panel-case"); os.chdir("panel-case"); run("init"); run("part", "create", "panel")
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

for i in range(n):
    x, y = 10 + 30 * i, 200
    sketch(f"f{i}s", [(x+r, y), (x+w-r, y), (x+w, y+r), (x+w, y+h-r), (x+w-r, y+h), (x+r, y+h), (x, y+h-r), (x, y+r)],
           {1: (x+w-r, y+r), 3: (x+w-r, y+h-r), 5: (x+r, y+h-r), 7: (x+r, y+r)}, 0.8)
    put(f"f{i}", {"format": 29, "type": "form", "shape": "offset", "sketch": f"f{i}s", "loops": ["s0"], "target": "body",
                  "height": f"{H} mm", "radius": f"{R} mm", "ramp": {"angle": f"{angle} deg"}, "direction": "down"})
p = json.load(open("parts/panel/part.json")); p["features"] = order; json.dump(p, open("parts/panel/part.json", "w"), indent=2)
c = lambda: sum(resource.getrusage(resource.RUSAGE_CHILDREN)[:2])
t, u = time.time(), c(); out = run("rebuild"); print(f"{time.time() - t:.1f} s, {c() - u:.1f} s of CPU, exit {out.returncode}")
