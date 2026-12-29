"""Reading the released ryucad's JSON, and the geometry the probes share. Lengths in mm."""
import json, math, os, subprocess, sys
RYUCAD = os.environ["RYUCAD"]
HERE = os.path.dirname(os.path.abspath(__file__))
CAT = {(r["process"], r["check"]): r for r in json.load(open(HERE + "/catalogue.json"))["checks"]}
def call(project, *args):
    p = subprocess.run([RYUCAD, *args, "-C", project], capture_output=True, text=True)
    return json.loads(p.stdout or p.stderr)
def ask(project, *args):
    a = call(project, *args)
    if not a["ok"]: raise RuntimeError(f"{args}: {a['error']['code']}: {a['error']['message'][:200]}")
    return a["result"]
def dot(a, b): return sum(x * y for x, y in zip(a, b))
def sub(a, b): return [x - y for x, y in zip(a, b)]
def seg_seg(a, b, c, d):
    """Least distance between segments ab and cd in the plane."""
    def cr(o, p, q): return (p[0]-o[0])*(q[1]-o[1]) - (p[1]-o[1])*(q[0]-o[0])
    if cr(a, b, c) * cr(a, b, d) < 0 and cr(c, d, a) * cr(c, d, b) < 0: return 0.0
    def ps(p, s, e):
        v = sub(e, s); n = dot(v, v); t = max(0, min(1, dot(sub(p, s), v) / n)) if n else 0
        return math.dist(p, [s[0] + t * v[0], s[1] + t * v[1]])
    return min(ps(a, c, d), ps(b, c, d), ps(c, a, b), ps(d, a, b))
def finding(part, check, entities, value, limits):
    """limits: {profile: number}; at fault below it (or above, for a ratio given as ('max', n))."""
    out = {"part": part, "check": check, "entities": entities, "value": value if value is None else round(value, 4), "limits": limits}
    v = {}
    for k, l in limits.items():
        if value is None or l is None: v[k] = "cannot_say"
        elif isinstance(l, tuple): v[k] = "fault" if value > l[1] + 1e-6 else "clear"
        else: v[k] = "fault" if value < l - 1e-6 else "clear"
    out["verdict"] = v
    return out
def faults(fs): return [f for f in fs if "fault" in f["verdict"].values()]
class Solid:
    """One solid's faces and edges from `inspect`."""
    def __init__(self, body):
        self.b = body; self.faces = {f["name"]: f for f in body["faces"]}; self.edges = {e["name"]: e for e in body["edges"]}
        self.points = {v["name"]: [1e3 * c for c in v["point"]] for v in body["vertices"]}
        self.of = {n: [] for n in self.faces}
        for e in self.edges.values():
            for f in set(e["faces"]): self.of[f].append(e)
    def normal(self, f):
        """A plane's normal out of the material: `inspect` gives the surface's own, which a cut's face reverses."""
        s = self.faces[f]["surface"]
        if s["type"] != "plane": return None
        return [-c for c in s["frame"]["z"]] if self.faces[f]["reversed"] else s["frame"]["z"]
    def corners(self, f): return [self.points[v] for e in self.of[f] for v in (e["start"], e["end"]) if v in self.points]
    def sharp_concave(self):
        """Sharp concave straight edges between two planes: material fills more than half a turn."""
        out = []
        for e in self.edges.values():
            fs = e["faces"]
            if len(fs) != 2 or e["curve"]["type"] != "line": continue
            a, b = self.normal(fs[0]), self.normal(fs[1])
            if not a or not b or dot(a, b) > 0.9999: continue
            # Into face b from the edge's middle, within b: b's loops tell which way.
            p, q = self.points[e["start"]], self.points[e["end"]]
            d = [x / math.dist(p, q) for x in sub(q, p)]
            w = [b[1]*d[2]-b[2]*d[1], b[2]*d[0]-b[0]*d[2], b[0]*d[1]-b[1]*d[0]]
            m = [(x + y) / 2 for x, y in zip(p, q)]
            side = self.inside(fs[1], m, w)
            if side and side * dot(w, a) > 1e-9: out.append(e)
        return out
    def inside(self, f, m, w):
        """+1 if m + tiny w lies in planar face f, -1 if m - tiny w does (ray parity on its straight edges and sampled arcs)."""
        n = self.normal(f); u = w; v = [n[1]*u[2]-n[2]*u[1], n[2]*u[0]-n[0]*u[2], n[0]*u[1]-n[1]*u[0]]
        P = lambda p: (dot(sub(p, m), u), dot(sub(p, m), v))
        segs = []
        for e in self.of[f]:
            pts = [P(p) for p in self.sample(e)]
            segs += list(zip(pts, pts[1:]))
        def odd(x):
            c = 0; y = 1.2345e-5
            for (x0, y0), (x1, y1) in segs:
                if (y0 > y) != (y1 > y) and x0 + (y - y0) * (x1 - x0) / (y1 - y0) > x: c += 1
            return c % 2 == 1
        r, l = odd(1e-3), odd(-1e-3)
        return 0 if r == l else (1 if r else -1)
    def sample(self, e, n=48):
        c = e["curve"]
        if c["type"] == "line": return [self.points[e["start"]], self.points[e["end"]]]
        if c["type"] == "circle":
            f = c["frame"]; z, x = f["z"], f["x"]; y = [z[1]*x[2]-z[2]*x[1], z[2]*x[0]-z[0]*x[2], z[0]*x[1]-z[1]*x[0]]
            a, b = e["interval"]
            return [[1e3 * (o + c["radius"] * (math.cos(t) * i + math.sin(t) * j)) for o, i, j in zip(f["origin"], x, y)] for t in (a + (b - a) * k / n for k in range(n + 1))]
        return [self.points[e["start"]], self.points[e["end"]]] if e.get("start") in self.points else []
    def shells(self):
        seen, out = set(), []
        for f in self.faces:
            if f in seen: continue
            todo, group = [f], set()
            while todo:
                g = todo.pop()
                if g in group: continue
                group.add(g); todo += [h for e in self.of[g] for h in e["faces"]]
            seen |= group; out.append(group)
        return out
    def full_cylinders(self):
        """(face, diameter, hole?) of cylinder faces that go all the way round."""
        for n, f in self.faces.items():
            s = f["surface"]
            if s["type"] == "cylinder" and any(e["curve"]["type"] == "circle" and abs(abs(e["interval"][1] - e["interval"][0]) - 2 * math.pi) < 1e-9 for e in self.of[n]):
                yield n, 2e3 * s["radius"], f["reversed"]
def solids(project, part): return [Solid(b) for b in ask(project, "inspect", part)["bodies"] if "edges" in b]
def main(run):
    project, part = sys.argv[1:3]
    print(json.dumps(run(project, part), indent=1))
