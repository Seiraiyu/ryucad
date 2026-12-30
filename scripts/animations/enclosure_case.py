"""The RP2040 board's enclosure, built through ryucad's CLI:
enclosure_case.py <ryucad> <new folder> <board>.pcba.json. Every opening, button, light
pipe and screw sits where the board file ryueda wrote puts its part: the
script sets them as project parameters, so a part moved in ryueda moves its
opening. Millimetres in the board's own frame, z = 0 at its top copper."""
import json, os, subprocess, sys
exe, out, pcba = map(os.path.abspath, sys.argv[1:4]); os.makedirs(out)
def run(*a, ok=True):
    r = subprocess.run([exe, *map(str, a)], cwd=out, capture_output=True, text=True)
    try: v = json.loads(r.stdout)
    except ValueError: sys.exit(f"{a}: {r.stdout}{r.stderr}")
    if ok and not v["ok"]: sys.exit(f"{a}: {json.dumps(v['error'])[:1500]}")
    return v.get("result", v)
def add(part, kind, fid, *more): return run("feature", "add", part, kind, "--id", fid, *more)
def vec(v): return ",".join(c if isinstance(c, str) else f"{c:g} mm" for c in v)
def box(part, fid, lo, hi, op=None):
    add(part, "box", fid, f"--origin={vec(lo)}", *[x for k, a, b in zip("xyz", lo, hi) for x in ("--param", f"{k}={b - a:g} mm")], *(["--operation", op] if op else []))
def cyl(part, fid, r, h, at, z="0,0,1", x="1,0,0", op=None, target=None):
    add(part, "cylinder", fid, f"--origin={vec(at)}", f"--z={z}", f"--x={x}", "--param", f"radius={r:g} mm", "--param", f"height={h:g} mm", *(["--operation", op] if op else []), *(["--target", target] if target else []))
def edges(part, want):
    """References of the first body's edges `want(kind, points)` picks; a line by its ends, a circle by its centre and radius, in mm."""
    b = run("inspect", part)["bodies"][0]; v = {p["name"]: [c * 1e3 for c in p["point"]] for p in b["vertices"]}; got = []
    for e in b["edges"]:
        c = e["curve"]; s, t = v.get(e.get("start")), v.get(e.get("end"))
        if s and t and want(c["type"], s, t): got.append(f"{part}/{b['name'] if 'name' in b else b['solid']}/{e['name']}")
    return got
def blend(part, kind, fid, size, want):
    es = edges(part, want)
    if not es: sys.exit(f"{part}/{fid}: no edge")
    add(part, kind, fid, "--radius" if kind == "fillet" else "--d", f"{size:g} mm", *[x for e in es for x in ("--edge", e)])
near = lambda a, b: abs(a - b) < 1e-4
upright = lambda x0, x1: (lambda k, s, t: k == "line" and near(s[0], t[0]) and near(s[1], t[1]) and (near(s[0], x0) or near(s[0], x1)))
level = lambda z: (lambda k, s, t: near(s[2], z) and near(t[2], z))

d = json.load(open(pcba)); P = {p["designator"]: [c / 1e6 for c in p["at"]] for p in d["parts"].values()}
H = [[c / 1e6 for c in h["at"]] for h in d["board"]["holes"] if h["kind"] == "hole"]
run("init", "--unit", "mm", "--no-agents-md")
run("param", "set", "--project", *[f"{n.lower()}_{a}={v:g} mm" for n in ("J2", "J6", "SW1", "SW2", "D2", "D3", "U3") for a, v in zip("xy", P[n])], *[f"mh{i+1}_{a}={v:g} mm" for i, h in enumerate(H) for a, v in zip("xy", h)])
at = lambda n, z: (f"{n}_x", f"{n}_y", z)
run("import", pcba)

X0, X1, Y0, Y1, SPLIT, TOP, BOTTOM = -3, 55, -8.5, 30.5, -1.5862, 7, -6.6
W, ROOF, FLOOR, SEAT = 2.4, 4.8, -4.6, 4.1
B = ["button-sw1", "button-sw2", "pipe-d2", "pipe-d3"]
def shell(part, z0, z1, c0, c1, outer):
    run("part", "create", part)
    box(part, "body", (X0, Y0, z0), (X1, Y1, z1)); blend(part, "fillet", "corners", 5.5, upright(X0, X1))
    blend(part, "chamfer", "edge", 1.2, level(outer))
    box(part, "cavity", (X0 + W, Y0 + W, c0), (X1 - W, Y1 - W, c1), "cut"); blend(part, "fillet", "inside", 3, upright(X0 + W, X1 - W))
def slot(part, fid, wall, y, z, w, h):       # a rounded opening through the wall at x
    lo, hi = wall
    add(part, "box", fid, f"--origin={vec((lo, f'{y} - {(w - h) / 2:g} mm', z - h / 2))}", "--param", f"x={hi - lo:g} mm", "--param", f"y={w - h:g} mm", "--param", f"z={h:g} mm", "--operation", "cut")
    for s, k in (("-", "a"), ("+", "b")): cyl(part, f"{fid}-{k}", h / 2, hi - lo, (lo, f"{y} {s} {(w - h) / 2:g} mm", z), "1,0,0", "0,1,0", "cut")

shell("lid", SPLIT, TOP, SPLIT - 1, ROOF, TOP)
for i in range(4): cyl("lid", f"post-{i+1}", 3.4, ROOF + .5, at(f"mh{i+1}", 0), op="join")
slot("lid", "usb-c", (X0 - 1, X0 + W + .5), "j2_y", 1.66, 9.8, 4.1); slot("lid", "usb-micro", (X1 - W - .5, X1 + 1), "j6_y", 1.35, 8.4, 3.4)
blend("lid", "chamfer", "usb-c-lead", .7, lambda k, s, t: near(s[0], X0) and near(t[0], X0) and -1.2 < s[2] < 5 and -1.2 < t[2] < 5)
blend("lid", "chamfer", "usb-micro-lead", .7, lambda k, s, t: near(s[0], X1) and near(t[0], X1) and -1.2 < s[2] < 5 and -1.2 < t[2] < 5)
for i in range(4):
    add("lid", "point", f"seat-{i+1}", "--by", "coordinates", "--coordinates", vec(at(f"mh{i+1}", TOP)))
    add("lid", "hole", f"screw-{i+1}", "--spec", "CBORE ISO4762 M2.5 THRU", "--target", "body", "--at", f"lid/seat-{i+1}")
for n in ("sw1", "sw2"): cyl("lid", f"{n}-hole", 2.3, 5, at(n, 3), op="cut")
for n in ("d2", "d3"): cyl("lid", f"{n}-hole", .7, 5, at(n, 3), op="cut")
for k in range(5):                           # vents over the RP2040
    x = f"u3_x + {(k - 2) * 3:g} mm"
    add("lid", "box", f"vent-{k+1}", f"--origin={vec((f'{x} - 0.7 mm', 'u3_y - 5 mm', ROOF - 1))}", "--param", "x=1.4 mm", "--param", "y=10 mm", "--param", "z=5 mm", "--operation", "cut")
    for s in "-+": cyl("lid", f"vent-{k+1}{'a' if s == '-' else 'b'}", .7, 5, (x, f"u3_y {s} 5 mm", ROOF - 1), op="cut")

shell("base", BOTTOM, SPLIT, FLOOR, SPLIT + 1, BOTTOM)
for i in range(4):
    cyl("base", f"boss-{i+1}", 3.4, SPLIT - FLOOR + .5, at(f"mh{i+1}", FLOOR - .5), op="join")
    cyl("base", f"pocket-{i+1}", 1.8, 3.6, at(f"mh{i+1}", SPLIT - 3.4), op="cut"); cyl("base", f"pilot-{i+1}", 1.4, 2, at(f"mh{i+1}", -6), op="cut")

run("part", "create", "insert"); cyl("insert", "body", 1.8, 3.4, (0, 0, 0))
add("insert", "point", "top", "--by", "coordinates", "--coordinates", "0,0,3.4 mm"); add("insert", "hole", "thread", "--spec", "M2.5x0.45-6H THRU", "--target", "body", "--at", "insert/top")
run("part", "create", "button"); cyl("button", "body", 2.1, 6.2, (0, 0, 1.6)); cyl("button", "flange", 2.6, 1, (0, 0, 3.7), op="join"); blend("button", "chamfer", "soft", .4, level(7.8))
run("part", "create", "pipe"); cyl("pipe", "body", .65, 6.1, (0, 0, 1.15))
run("part", "create", "foot"); cyl("foot", "body", 3, 1, (0, 0, -1))
run("part", "create", "usb_micro")          # ours: KiCad has no model of J6's part
def ub(f, lo, hi, op=None): box("usb_micro", f, lo, hi, op)
ub("body", (-3.75, -3.1, 0), (3.75, 2.1, 2.6)); ub("mouth", (-3.45, -4, .35), (3.45, 1.4, 2.3), "cut"); ub("tongue", (-2.6, -2.6, 1.35), (2.6, 1.8, 1.9), "join")

json.dump({"kind": "ryucad.components", "format": 1, "series": {"SHCS": {"family": "socket_head_screw", "note": "ISO 4762 M2.5", "sizes": {"M2.5": {"head_diameter": "4.5 mm", "head_height": "2.5 mm", "socket_across_flats": "2 mm", "socket_depth": "1.1 mm"}}}}}, open(f"{out}/components.json", "w"), indent=2)
run("part", "create", "--assembly", "product")
def inst(i, of, p=(0, 0, 0), z="0,0,1", x="1,0,0"): add("product", "instance", i, "--of", of, f"--origin={vec(p)}", f"--z={z}", f"--x={x}", "--fixed")
inst("board", "pico"); inst("base", "base"); inst("lid", "lid"); inst("j6", "usb_micro", at("j6", 0), x="0,1,0")
for i in range(4): inst(f"insert-{i+1}", "insert", at(f"mh{i+1}", SPLIT - 3.4))
for n in ("sw1", "sw2"): inst(f"button-{n}", "button", at(n, 0))
for n in ("d2", "d3"): inst(f"pipe-{n}", "pipe", at(n, 0))
for i, (x, y) in enumerate([(X0 + 8, Y0 + 8), (X1 - 8, Y0 + 8), (X1 - 8, Y1 - 8), (X0 + 8, Y1 - 8)]): inst(f"foot-{i+1}", "foot", (x, y, BOTTOM))
for i in range(4): run("components", "place", "SHCS:M2.5", "--into", "product", "--dimension", "length=10mm", "--part", "screw", "--id", f"screw-{i+1}", f"--origin={vec(at(f'mh{i+1}', SEAT))}")
run("colour", "product/pipe-d2", "--colour", "#46a6ff"); run("colour", "product/pipe-d3", "--colour", "#ff4d42")
steps = [(S := [f"screw-{i+1}" for i in range(4)], 24), (S + ["lid"] + B, 30), (["button-sw1", "button-sw2", "pipe-d2", "pipe-d3"], -20), (S + ["lid", "board", "j6"] + B, 12), ([f"insert-{i+1}" for i in range(4)], 5)]
run("explode", "save", "product", "open", "--steps", json.dumps([{"instances": i, "translate": [0, 0, f"{z} mm"]} for i, z in steps]))
for p, c in {"lid": "#eceef1", "base": "#2f9e97", "button": "#f0883e", "insert": "#d8a640", "screw": "#8d949e", "foot": "#30343b", "usb_micro": "#c9ced6", "pico-board": "#1d7f4f"}.items(): run("colour", p, "--colour", c)
print(json.dumps(run("rebuild", ok=False))[:600])
