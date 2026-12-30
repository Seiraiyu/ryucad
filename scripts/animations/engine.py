"""The five-cylinder radial engine in ryucad's README animations, built
through ryucad's CLI only: python3 -I engine.py <ryucad> <new folder>.
A crank on a revolute mate, five rods on its pin, five pistons in their
barrels: one drive on the crank moves them all. Millimetres, crank along z.
"""
import json, math, os, subprocess, sys

exe, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
os.makedirs(out)
N, THROW, ROD, PITCH, THICK = 5, 18, 62, 4.4, 4.0

def run(*a):
    r = subprocess.run([exe, *map(str, a)], cwd=out, capture_output=True, text=True)
    try: v = json.loads(r.stdout)
    except ValueError: sys.exit(f"{a}: {r.stdout}{r.stderr}")
    if not v["ok"]: sys.exit(f"{a}: {json.dumps(v['error'])[:1500]}")
    return v["result"]

def vec(v): return ",".join(f"{c:.12g}" for c in v)
def add(part, kind, fid, at=(0, 0, 0), z=(0, 0, 1), x=(1, 0, 0), op=None, target=None, size=None, **p):
    if size: p = dict(zip(("x", "y", "z"), size))
    a = ["feature", "add", part, kind, "--id", fid, f"--origin={vec(at)}", f"--z={vec(z)}", f"--x={vec(x)}"]
    for k, v in p.items(): a += ["--param", f"{k}={v}"]
    if op: a += ["--operation", op]
    if target: a += ["--target", target]
    run(*a)
def cyl(part, fid, r, h, at=(0, 0, 0), z=(0, 0, 1), x=(1, 0, 0), **k):
    add(part, "cylinder", fid, at, z, x, radius=r, height=h, **k)
def polar(r, deg, z=0): t = math.radians(deg); return (r * math.cos(t), r * math.sin(t), z)
def part(name, *a): run("part", "create", name, *a)

run("init", "--unit", "mm", "--no-agents-md")
ANG = [90 + k * 360 / N for k in range(N)]
AX = (0, 0, 1)

part("case")
cyl("case", "drum", 57, 52, (0, 0, -28))
for k, a in enumerate(ANG): cyl("case", f"boss-{k+1}", 23.5, 28, polar(34, a), polar(1, a), AX, op="join")
cyl("case", "cavity", 50, 60, (0, 0, -22), op="cut")
for k, a in enumerate(ANG): cyl("case", f"port-{k+1}", 19.5, 40, polar(30, a), polar(1, a), AX, op="cut")
cyl("case", "bearing", 9, 20, (0, 0, -40), op="cut")
for k in range(10): cyl("case", f"tap-{k+1}", 1.6, 9, polar(53.5, 90 + 18 + 36 * k, 16), op="cut")

part("cover")
cyl("cover", "disc", 57, 5, (0, 0, 24))
add("cover", "cone", "nose", (0, 0, 29), radius=26, height=14, top_radius=15, op="join")
cyl("cover", "bearing", 9, 40, (0, 0, 15), op="cut")
for k in range(10): cyl("cover", f"hole-{k+1}", 2.1, 12, polar(53.5, 90 + 18 + 36 * k, 20), op="cut")

part("crank")
cyl("crank", "pin", 8, 24, (THROW, 0, -12))
for side, z in (("rear", -17), ("front", 11.6)):
    cyl("crank", f"cheek-{side}", 12, 5.4, (THROW, 0, z), op="join")
    cyl("crank", f"web-{side}", 15, 5.4, (0, 0, z), op="join")
    cyl("crank", f"weight-{side}", 31.5, 5.4, (0, 0, z), op="join")
cyl("crank", "main-rear", 8.8, 24, (0, 0, -40), op="join")
cyl("crank", "main-front", 8.8, 36, (0, 0, 16), op="join")
cyl("crank", "flange", 20, 5, (0, 0, 52), op="join")
for k in range(5): cyl("crank", f"flange-hole-{k+1}", 2.6, 10, polar(14.5, 72 * k, 50), op="cut")

part("barrel")   # along z, from the crank's axis outwards
cyl("barrel", "sleeve", 19.4, 50, (0, 0, 50))
cyl("barrel", "foot", 23.5, 3, (0, 0, 62), op="join")
for k in range(8): cyl("barrel", f"fin-{k+1}", 27, 1.4, (0, 0, 68 + 3.6 * k), op="join")
cyl("barrel", "bore", 17.1, 60, (0, 0, 45), op="cut")

part("head")
cyl("head", "deck", 27, 5, (0, 0, 100))
cyl("head", "dome", 21, 12, (0, 0, 104), op="join")
for k, s in enumerate((-1, 1)):
    add("head", "box", f"rocker-{k+1}", (-6.5, 9 * s - 6.5, 114), size=(13, 13, 9), op="join")
cyl("head", "chamber", 15, 5, (0, 0, 97), op="cut")
cyl("head", "plug", 3, 18, (0, 0, 108), op="cut")

part("piston")   # its wrist pin at the origin, along x
cyl("piston", "body", 16.9, 24, (0, 0, -10))
cyl("piston", "inside", 13.6, 18, (0, 0, -11), op="cut")
for k in range(3):
    cyl("piston", f"groove-{k+1}", 20, 1.1, (0, 0, 5.4 + 2.6 * k), op=None)
    cyl("piston", f"core-{k+1}", 15.8, 3, (0, 0, 4.4 + 2.6 * k), op="cut", target=f"groove-{k+1}")
    run("feature", "add", "piston", "boolean", "--id", f"ring-{k+1}", "--op", "subtract", "--target", "body", "--tool", f"groove-{k+1}")
cyl("piston", "wrist", 3.4, 33, (-16.5, 0, 0), (1, 0, 0), (0, 1, 0), op="join", target="body")

part("rod")      # big end at the origin, along x; thickness along z
cyl("rod", "big", 12.5, THICK, (0, 0, -THICK / 2))
cyl("rod", "small", 6.2, THICK, (ROD, 0, -THICK / 2), op="join")
add("rod", "box", "shank", (4, -3.6, -THICK / 2), size=(ROD - 6, 7.2, THICK), op="join")
cyl("rod", "big-bore", 8.1, 10, (0, 0, -5), op="cut")
cyl("rod", "small-bore", 3.5, 10, (ROD, 0, -5), op="cut")

part("engine", "--assembly")
def inst(i, of, at=(0, 0, 0), z=(0, 0, 1), x=(1, 0, 0), fixed=False):
    run("feature", "add", "engine", "instance", "--id", i, "--of", of, f"--origin={vec(at)}", f"--z={vec(z)}", f"--x={vec(x)}", *(["--fixed"] if fixed else []))
def mate(i, form, a, b, ao=None, bo=None, *more):
    c = ["feature", "add", "engine", "mate", "--id", i, "--form", form, "--a", f"engine/{a}", "--b", f"engine/{b}"]
    if ao: c += ["--a-offset", json.dumps(ao)]
    if bo: c += ["--b-offset", json.dumps(bo)]
    run(*c, *more)
def mms(*v): return [f"{c:.12g} mm" for c in v]
inst("case", "case", fixed=True); inst("cover", "cover", fixed=True); inst("crank", "crank")
mate("turn", "revolute", "case", "crank")
for k, a in enumerate(ANG):
    n = k + 1; z = (k - 2) * PITCH; t = math.radians(a)
    inst(f"barrel-{n}", "barrel", z=polar(1, a), x=AX, fixed=True)
    inst(f"head-{n}", "head", z=polar(1, a), x=AX, fixed=True)
    r = THROW * math.cos(t) + math.sqrt(ROD**2 - (THROW * math.sin(t))**2)
    end = polar(r, a); d = ((end[0] - THROW) / ROD, end[1] / ROD, 0)
    inst(f"rod-{n}", "rod", (THROW, 0, z), x=d)
    inst(f"piston-{n}", "piston", end, z=polar(1, a), x=AX)
    mate(f"big-{n}", "revolute", "crank", f"rod-{n}", {"origin": mms(THROW, 0, z)})
    mate(f"bore-{n}", "slider", f"barrel-{n}", f"piston-{n}")
    # the wrist: the piston's x is the crank's axis
    mate(f"wrist-{n}", "cylindrical", f"piston-{n}", f"rod-{n}", {"rotate": [{"about": "y", "angle": "90 deg"}]}, {"origin": mms(ROD, 0, 0)})
run("materials", "set", "steel", "--density", "7850 kg/m^3", "--default")
for p, c in dict(case="#c9ced6", cover="#c9ced6", barrel="#7f8a99", head="#2f9e97", piston="#f0b545", rod="#d9543f", crank="#4f86d9").items():
    run("colour", p, "--colour", c)
run("motion", "save", "engine", "spin", "--steps", "121", "--drives", json.dumps([{"mate": "turn", "angle": {"from": "0 deg", "to": "360 deg"}}]))
print(json.dumps(run("assembly", "solve", "engine"))[:1500])
