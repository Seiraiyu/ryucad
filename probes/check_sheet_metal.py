import math, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
def look(name, t):
    d = {float(k): v for k, v in CAT["sheet_metal", name]["limits"]["jlccnc"].items()}
    return next((v for k, v in d.items() if abs(k - t) < 1e-6), None)
def run(project, part, solid=None, fixed=()):
    who = [part] + ([solid] if solid else [])
    s = ask(project, "sheet", *who); f = ask(project, "flat", *who, *fixed)
    t = s["thickness_m"] * 1e3; out = []; F = lambda *a: out.append(finding(part, *a))
    F("sheet_stock", [], 1.0 if look("flange_length", t) else 0.0, {"jlccnc": 1.0})
    box = f["box_mm"]; F("sheet_stock", ["flat"], max(box[1][0] - box[0][0], box[1][1] - box[0][1]), {"jlccnc": ("max", 800.0)})
    for b in s["bends"]: F("bend_radius", [b["bend"]], b["radius_m"] * 1e3, {"jlccnc": look("bend_radius", t), "generic": t})
    # Strips: each bend's two tangent lines in the flat.
    strips = []
    for l in f["bend_lines"]:
        a, b = l["from_mm"], l["to_mm"]; n = math.dist(a, b); d = [(b[0]-a[0])/n, (b[1]-a[1])/n]; q = [-d[1], d[0]]; h = l["developed_mm"] / 2
        r = l["radius_mm"]; mould = (r + t) * math.tan(math.radians(l["angle_deg"]) / 2) if l["angle_deg"] < 179 else None
        strips.append((l["bend"], a, b, q, h, mould))
    loops = [circle(l["segments"][0]) if l["segments"][0]["kind"] == "circle" else [seg for g in l["segments"] for seg in zip(g["polyline_mm"], g["polyline_mm"][1:])] for l in f["loops"]]
    outline = [x for l, segs in zip(f["loops"], loops) if l["outer"] for x in segs]
    for i, (bend, a, b, q, h, mould) in enumerate(strips):
        for side in (1, -1):
            best = (math.inf, None)
            L = math.dist(a, b); skip = min(4 * t, L / 4)  # a corner's relief notch beside a bend's end isn't the flange
            for k in range(1, 40):
                p = [a[j] + (b[j] - a[j]) * (skip + (L - 2 * skip) * k / 40) / L + side * h * q[j] for j in (0, 1)]; w = [side * c for c in q]
                for kind, segs in [("edge", outline)] + [(o[0], [line(o, 1), line(o, -1)]) for j, o in enumerate(strips) if j != i]:
                    for c, d in segs:
                        x = ray(p, w, c, d)
                        if x is not None and x > 1e-6 and x < best[0]: best = (x, kind)
            if best[1] is None: continue
            second = best[1] != "edge"; other = next((o[5] for o in strips if o[0] == best[1]), 0)
            v = None if mould is None or other is None else best[0] + mould + (other or 0)
            name = "flange_between_bends" if second else "flange_length"
            F(name, [bend] + ([best[1]] if second else []), v, {"jlccnc": look(name, t), **({} if second else {"generic": 4 * t})})
    holes = [(l, g) for l, g in zip(f["loops"], loops) if not l["outer"] and not l.get("form")]
    for i, (l, g) in enumerate(holes):
        round_ = l["segments"][0]["kind"] == "circle"; e = [l["segments"][0]["edge"]]; rad = l["segments"][0]["radius_mm"] if round_ else 0
        if round_: F("hole_diameter", e, 2 * rad, {"jlccnc": max(t / 2, 1), "generic": t})
        far = lambda segs: min(seg_seg(*x, *y) for x in g for y in segs) - rad
        if strips:
            v, o = min((far([line(o, 1), line(o, -1)]), o[0]) for o in strips)
            n = "hole_to_bend" if round_ else "cutout_to_bend"; F(n, e + [o], v, {"jlccnc": look(n, t), "generic": 2 * t})
        F("hole_to_edge", e, far(outline), {"generic": t})
        for m, h2 in holes[i + 1:]:
            r2 = m["segments"][0]["radius_mm"] if m["segments"][0]["kind"] == "circle" else 0
            v = far(h2) - r2
            if v < 1: F("hole_spacing", e + [m["segments"][0]["edge"]], v, {"jlccnc": 1.0})
    return out
def circle(g): return [(g["centre_mm"], g["centre_mm"])]  # the callers take the radius off
def line(o, side):
    _, a, b, q, h, _m = o
    return [a[0] + side * h * q[0], a[1] + side * h * q[1]], [b[0] + side * h * q[0], b[1] + side * h * q[1]]
def ray(p, w, c, d):
    v = sub(d, c); k = w[0] * v[1] - w[1] * v[0]
    if abs(k) < 1e-12: return None
    r = sub(c, p); x = (r[0] * v[1] - r[1] * v[0]) / k; u = (r[0] * w[1] - r[1] * w[0]) / k
    return x if -1e-9 <= u <= 1 + 1e-9 else None
if __name__ == "__main__": main(run)
