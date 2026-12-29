"""What each seeded part really measures, from ryucad's `inspect` of the built part alone: nothing from
mfg_parts.py or the truth file. RYUCAD=... python3 -I audit.py <project>"""
import json, math, os, sys
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
def area(s, f):
    """A planar face's area, by its edges' samples (arcs to 0.1 %)."""
    n = s.normal(f); t = [0, 0, 0]
    # Loops from edges: sum signed by the side the face lies on.
    tot = 0
    for e in s.of[f]:
        pts = s.sample(e)
        for p, q in zip(pts, pts[1:]):
            if math.dist(p, q) < 1e-9: continue
            d = [x / math.dist(p, q) for x in sub(q, p)]
            w = [n[1]*d[2]-n[2]*d[1], n[2]*d[0]-n[0]*d[2], n[0]*d[1]-n[1]*d[0]]
            m = [(x + y) / 2 for x, y in zip(p, q)]
            side = s.inside(f, m, w)
            tot += -side * dot(w, m) * math.dist(p, q) / 2   # divergence theorem in the plane
    return tot
for part in sorted(os.listdir(sys.argv[1] + "/parts")):
    for s in solids(sys.argv[1], part):
        o = lambda x: x.get("origin", {}).get("feature", "?")
        print("==", part, "bounds", s.b["bounds"]["max_value"], "shells", len(s.shells()))
        conc = {e["name"] for e in s.sharp_concave()}; ang = {}
        for e in s.edges.values():
            if len(e["faces"]) != 2 or e["curve"]["type"] != "line": continue
            a, b = map(s.normal, e["faces"])
            if not a or not b: continue
            t = math.degrees(math.acos(max(-1, min(1, dot(a, b)))))
            t = 180 + t if e["name"] in conc else 180 - t
            if abs(t - 90) > 1e-6: ang.setdefault(round(t, 4), []).append(tuple(sorted({o(s.faces[f]) for f in e["faces"]})))
        print("   edges by angle through the material (90 left out):", {k: (len(v), sorted(set(v))) for k, v in sorted(ang.items())})
        lo = min(p[2] for p in s.points.values())
        for f, d in s.faces.items():
            n = s.normal(f)
            if n and n[2] < -1e-9:
                z = [p[2] for p in s.corners(f)]
                if z and max(z) <= lo + 1e-6: continue
                print(f"   looks down: {o(d)}, {math.degrees(math.acos(-n[2])):.3f} deg from horizontal, z {min(z):.3f} to {max(z):.3f}, {area(s, f):.3f} mm2")
            c = d["surface"]
            if c["type"] != "plane":
                z = c["frame"]["z"]; pts = [q for e in s.of[f] for q in s.sample(e)]
                h = [dot(p, z) for p in pts]; span = (max(h) - min(h)) if h else None
                turn = max([abs(e["interval"][1] - e["interval"][0]) for e in s.of[f] if e["curve"]["type"] == "circle"] or [0])
                at = [round(1e3 * x, 3) for x in c["frame"]["origin"]]
                print(f"   {c['type']}: {o(d)}, {'hole or inner corner' if d['reversed'] else 'outside'}, radius {1e3 * c.get('radius', 0):.4f}, axis {[round(x, 3) for x in z]} at {at}, length {span and round(span, 4)}, turn {math.degrees(turn):.1f}", f"half angle {math.degrees(c['half_angle']):.3f}" if "half_angle" in c else "")
