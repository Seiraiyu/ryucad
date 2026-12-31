"""Parts with known manufacturing faults (ryumfg 0.A, design 1809): six
pairs, each `-bad` part with a `-good` twin of the same features at sizes
a shop would take. `mfg-parts.truth.json` beside this script records what
each twin measures, by arithmetic from the sizes here. Through ryucad's
CLI only; see model.py.
"""

import math
import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from model import main, mm  # noqa: E402

Z = (0, 0, 1)
X = (1, 0, 0)
Y = (0, 1, 0)


def polygon(points):
    n = len(points)
    ops = [{"op": "add", "id": f"p{i}", "type": "point", "at": [f"{mm(x)} mm", f"{mm(y)} mm"]}
           for i, (x, y) in enumerate(points, 1)]
    ops += [{"op": "add", "type": "fix", "a": f"p{i}"} for i in range(1, n + 1)]
    ops += [{"op": "add", "id": f"l{i}", "type": "line", "start": f"p{i}", "end": f"p{i % n + 1}"}
            for i in range(1, n + 1)]
    return ops


def box_cut(p, part, fid, low, high):
    """A box from `low` to `high` cut from the part's solid."""
    size = {k: mm(b - a) + "mm" for k, a, b in zip("xyz", low, high)}
    p.add(part, "box", fid, size, (low, Z, X), operation="cut")


def spot(p, part, fid, at):
    """A sketch with one point at `at` (x, y, z), to drill down from."""
    sk = p.sketch(part, [
        {"op": "add", "id": "p1", "type": "point", "at": ["0 mm", "0 mm"]},
        {"op": "add", "type": "fix", "a": "p1"},
    ], fid=f"{fid}-at", place=(at, Z, X))
    return sk


def hole(p, part, fid, at, diameter, depth, **flags):
    """A hole drilled down at `at` (x, y, z)."""
    sk = spot(p, part, fid, at)
    p.add(part, "hole", fid, sketch=sk, point="p1", diameter=f"{mm(diameter)} mm", depth=depth,
          **flags)


def line_edge(e, along):
    c = e["curve"]
    return c["type"] == "line" and abs(c["dir"]["xyz".index(along)]) > 0.999


def sheet(p, part, radius, length, clear, slot_clear, small):
    """A 60 x 40 x 2 mm plate with a flange down along y = 0. The bend
    line lies the radius and the thickness in from that edge."""
    b = p.part(part)
    line = radius + 2
    p.sketch(b, polygon([(0, 0), (60, 0), (60, 40), (0, 40)]), fid="outline", place=((0, 0, 0), Z, X))
    p.add(b, "base_flange", "plate", sketch="outline", thickness="2 mm", radius=f"{mm(radius)} mm",
          k_factor="0.44")
    edge = p.edges(b, "plate", lambda e: line_edge(e, "x")
                   and abs(e["curve"]["origin"][1]) < 1e-9 and abs(e["curve"]["origin"][2]) < 1e-9)
    p.add(b, "flange", "lip", edge=edge, angle="90 deg", length=f"{mm(length)} mm")
    hole(p, b, "screw", (15, line + clear + 2, 2), 4, "through_all")
    box_cut(p, b, "slot", (30, line + slot_clear, -1), (40, line + slot_clear + 3, 3))
    hole(p, b, "small", (50, 30, 2), small, "through_all")


def pocket(p, part, fid, low, high, radius):
    """A pocket open at the top, its four upright corners rounded."""
    box_cut(p, part, fid, low, high)
    if radius:
        corners = p.edges(part, "body", lambda e: line_edge(e, "z")
                          and any(abs(e["curve"]["origin"][0] * 1e3 - x) < 1e-6 for x in (low[0], high[0]))
                          and any(abs(e["curve"]["origin"][1] * 1e3 - y) < 1e-6 for y in (low[1], high[1])))
        p.add(part, "fillet", f"{fid}-corners", radius=f"{mm(radius)} mm", edge=corners)


def block(p, part, shallow, deep, drill, drill_depth, bottom, slot):
    b = p.part(part)
    p.add(b, "box", "body", {"x": 60, "y": 40, "z": 30})
    pocket(p, b, "shallow", (4, 4, 20), (24, 18, 30), shallow)
    pocket(p, b, "deep", (4, 22, 10), (24, 36, 30), deep)
    hole(p, b, "long", (34, 10, 30), drill, f"{mm(drill_depth)} mm", bottom="118 deg")
    hole(p, b, "blind", (34, 30, 30), 6, "10 mm", **bottom)
    box_cut(p, b, "slot", (46, -1, 22), (46 + slot, 41, 31))


def holes(p, part, tiny, limit, cut, thread, bottom):
    """`cut` is drilled from the top before 8 mm is milled off above it.
    `thread` and `bottom` are an M6's thread and drill depths."""
    b = p.part(part)
    p.add(b, "box", "body", {"x": 60, "y": 40, "z": 40})
    hole(p, b, "tiny", (8, 10, 40), tiny, "5 mm")
    hole(p, b, "limit", (20, 10, 40), 3, f"{mm(limit)} mm")
    hole(p, b, "cut", (50, 10, 40), 2, f"{mm(cut)} mm")
    for fid, x, (deep, drill) in (("thread", 10, thread), ("bottom", 28, bottom)):
        sk = spot(p, b, fid, (x, 28, 40))
        p.add(b, "hole", fid, sketch=sk, point="p1",
              spec=f"M6x1.0-6H {mm(deep)} DEEP, DRILL {mm(drill)} DEEP")
    box_cut(p, b, "milled", (40, -1, 32), (61, 41, 41))


def reach(p, part, undercut, deep, radius):
    b = p.part(part)
    p.add(b, "box", "body", {"x": 40, "y": 40, "z": 30})
    if undercut:
        box_cut(p, b, "slot", (7, 0, 22), (13, 40, 30))
        box_cut(p, b, "under", (4, 0, 16), (16, 40, 22))
    else:
        box_cut(p, b, "slot", (4, 0, 22), (16, 40, 30))
        box_cut(p, b, "under", (4, 0, 16), (16, 40, 22))
    pocket(p, b, "pocket", (22, 10, 30 - deep), (36, 30, 30), radius)


def wall(p, part, rib, pin, wedge):
    """`wedge` is the wedge's corners: its sharpest edge is its `edge_angle`."""
    b = p.part(part)
    p.add(b, "box", "body", {"x": 40, "y": 40, "z": 5})
    p.add(b, "box", "rib", {"x": 20, "y": rib, "z": 10}, ((5, 8, 5), Z, X), operation="join")
    p.add(b, "cylinder", "pin", {"radius": pin / 2, "height": 5}, ((32, 8, 5), Z, X),
          operation="join")
    p.sketch(b, polygon(wedge),
             fid="wedge-shape", place=((5, 20, 5), Z, X))
    p.add(b, "extrude", "wedge", sketch="wedge-shape", length="10 mm", operation="join")
    rim = p.edges(b, "body", lambda e: line_edge(e, "x")
                  and abs(e["curve"]["origin"][1] - 0.04) < 1e-9
                  and abs(e["curve"]["origin"][2] - 0.005) < 1e-9)
    p.add(b, "chamfer", "rim", d="0.5 mm", edge=rim)


def printed(p, part, overhang, vent):
    b = p.part(part)
    rise = 10 * math.tan(math.radians(overhang))
    # Every other face that looks down is steep enough to print: the
    # cavity's roof is a gable at 60 degrees, and the vent runs straight down.
    p.sketch(b, polygon([(0, 0), (20, 0), (20, 10), (30, 10 + rise), (30, 30), (0, 30)]),
             fid="side", place=((0, 20, 0), (0, -1, 0), X))
    p.add(b, "extrude", "body", sketch="side", length="20 mm")
    p.sketch(b, polygon([(5, 10), (15, 10), (15, 15), (10, 15 + 5 * math.tan(math.radians(60))), (5, 15)]),
             fid="cavity-side", place=((0, 15, 0), (0, -1, 0), X))
    p.add(b, "extrude", "cavity", sketch="cavity-side", length="10 mm", operation="cut")
    if vent:
        p.add(b, "cylinder", "vent", {"radius": 2.5, "height": 12}, ((10, 10, -1), Z, X),
              operation="cut")


def build(p):
    p.run("init", "--unit", "mm", "--no-agents-md")
    sheet(p, "sheet-bad", 0.5, 6, 1, 1.5, 1)
    sheet(p, "sheet-good", 2, 20, 8, 8, 4)
    block(p, "block-bad", 0, 0.5, 2, 28, {"bottom": "flat"}, 0.6)
    block(p, "block-good", 4, 4, 5, 20, {"bottom": "118 deg"}, 4)
    holes(p, "holes-bad", 1.5, 33, 29, (24, 32), (12, 14))
    holes(p, "holes-good", 3, 30, 27, (18, 24), (12, 15))
    reach(p, "reach-bad", True, 25, 1.5)
    reach(p, "reach-good", False, 8, 2)
    wall(p, "wall-bad", 0.4, 0.6, [(0, 0), (12, 0), (12, 12 * math.tan(math.radians(10)))])
    wall(p, "wall-good", 2, 4, [(0, 0), (4, 0), (2, 2 * math.sqrt(3))])
    printed(p, "print-bad", 30, False)
    printed(p, "print-good", 60, True)


if __name__ == "__main__":
    main(build)
