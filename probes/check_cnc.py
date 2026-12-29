import functools, math, re, sys, os, shutil, tempfile
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
def run(project, part):
    out = []; F = lambda *a: out.append(finding(part, *a))
    drilled = ask(project, "holes", part)["holes"]; bored = {h["feature"] for h in drilled}
    for s in solids(project, part):
        conc = s.sharp_concave(); at = {}
        for e in conc:
            for v in (e["start"], e["end"]): at.setdefault(v, []).append(e)
        done = set()
        for e in conc:
            if e["name"] in done: continue
            ends = [len(at[v]) >= 3 for v in (e["start"], e["end"])]
            if not any(ends): continue
            # Three concave edges meet: no tool, from any side, makes that corner. The upright one runs up to an open end.
            if all(ends): continue
            depth = math.dist(s.points[e["start"]], s.points[e["end"]]); done.add(e["name"])
            F("inner_corner_radius", [e["name"], s.faces[e["faces"][0]]["origin"].get("feature")], 0.0, {"jlccnc": depth / 10 + .5, "generic": depth / 5})
        for n, f in s.faces.items():
            q = f["surface"]
            if q["type"] != "cylinder" or not f["reversed"]: continue
            if any(n == c[0] for c in s.full_cylinders()) or f["origin"].get("feature") in bored: continue  # a hole cut into by another is still a hole
            ax = q["frame"]["z"]; hs = [dot(p, ax) for p in s.corners(n)]
            if not hs: continue
            depth = max(hs) - min(hs); r = q["radius"] * 1e3
            F("inner_corner_radius", [n, f["origin"].get("feature")], r, {"jlccnc": .5 if depth <= 3 else depth / 10 + .5, "generic": depth / 5})
    for h in drilled:
        d = h["sizes"].get("drill") or h["sizes"].get("diameter") or {}
        D = 1e3 * num(d); depth = h["depth"]; e = [h.get("ref") or h.get("hole")]
        if not D: continue
        F("drill_diameter", e, D, {"generic": 1.6})
        L = depth.get("drill") if isinstance(depth, dict) else None
        if L is None: L = h.get("through_m")
        F("hole_depth_ratio", e, 1e3 * L / D if L else None, {"generic": ("max", 10.0)})
        if L and "118DEG" not in h["spec"] and "DEG" not in h["spec"] and "THRU" not in h["spec"]: out.append({"part": part, "check": "hole_bottom_angle", "entities": e, "value": 180.0, "limits": {}, "verdict": {"info": "fault"}})
        t = depth.get("thread") if isinstance(depth, dict) else None
        if t: F("thread_depth", e, 1e3 * t / nominal(h, D), {"jlccnc": ("max", 3.0), "generic": ("max", 3.0)})
    # Narrow gaps: ryucad's own certified pairs, asked at the smallest tool.
    for f in close_pairs(project, part):
        if f["kind"] == "gap": F("slot_width", f["faces"], 1e3 * f["distance_m"], {"jlccnc": 2.0})
        elif f["kind"] == "wall": F("wall_thickness", f["faces"], 1e3 * f["distance_m"], {"jlccnc_metal": .5, "advised_metal": .8})
    return out
def close_pairs(project, part, limit="2 mm"):
    """ryucad's thin-wall findings for one part, asked of a copy of the project at `limit`."""
    return [f for f in pairs_of(project, limit) if f.get("part") == part and f["code"] == "faces_too_close"]
@functools.lru_cache(None)
def pairs_of(project, limit):
    with tempfile.TemporaryDirectory() as tmp:
        p = os.path.join(tmp, "p"); shutil.copytree(project, p)
        ask(p, "config", "set", "check.thin_wall", limit); a = call(p, "check", "--no-daemon")
        r = a["result"] if a["ok"] else a["error"]["details"]["report"]
        return r["findings"]
def nominal(h, drill):
    """A metric thread's nominal size, from its designation."""
    m = re.match(r"M([\d.]+)", h["spec"]); return float(m[1]) if m else drill
def num(d):
    if isinstance(d, (int, float)): return d
    for k in ("m", "nominal_m", "value_m", "diameter_m"):
        if isinstance(d, dict) and k in d: return d[k]
    return 0
if __name__ == "__main__": main(run)
