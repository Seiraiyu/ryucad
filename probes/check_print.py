import math, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from check_cnc import close_pairs
def run(project, part, up=(0, 0, 1)):
    out = []; F = lambda *a: out.append(finding(part, *a))
    for s in solids(project, part):
        F("closed_cavities", [s.b["solid"]], float(len(s.shells()) - 1), {"jlc3dp": ("max", 0.0), "generic": ("max", 0.0)})
        low = min(dot(p, up) for p in s.points.values())
        for n in s.faces:
            z = s.normal(n)
            if z is None: continue
            c = -dot(z, up); a = math.degrees(math.acos(max(-1, min(1, c))))
            on_bed = min(dot(q, up) for q in s.corners(n)) <= low + 1e-6 if s.corners(n) else False
            if c > 1e-9 and not on_bed and a < 90 - 1e-6: F("overhang_angle", [n], a, {"generic_filament": 45.0})
        for n, d, hole in s.full_cylinders():
            F("hole_diameter" if hole else "pin_diameter", [n], d, {"jlc3dp": 1.5 if hole else 2.0, "generic": .8})
    for f in close_pairs(project, part):
        if f["kind"] == "wall": F("wall_thickness", f["faces"], 1e3 * f["distance_m"], {"jlc3dp": 1.0, "generic": 1.0})
    return out
if __name__ == "__main__": main(run)
