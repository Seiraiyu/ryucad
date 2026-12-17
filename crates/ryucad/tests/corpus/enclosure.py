"""An enclosure for the buck supply's board (ryueda 9.D, design 1037): a
base (a box hollowed from the top, four standoffs under the board's
holes), a lid (a plate with a boss hanging over the board's lid keepout),
and the blank: the plate ryucad's `envelope` golden builds, feature for
feature (32 x 26 x 1.6 mm, four 3.2 mm holes 3.5 mm in from its corners,
a 3 x 6 mm notch in its left edge, one corner rounded 2 mm, and the
`lid` keepout sketch on top). The assembly `enclosure` places the base,
the blank on its standoffs as instance `board`, and the lid. The boss
comes down to 2.5 mm over the board's top, so a part of 2 mm or less
under the `lid` sketch clears it. Through ryucad's CLI only; see
model.py.
"""

import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from model import main  # noqa: E402

Z = (0, 0, 1)
X = (1, 0, 0)

# Where the blank stands in the enclosure (mm): 2 mm of air inside the
# walls, on 4 mm standoffs over a 2 mm floor.
BOARD_AT = (4, 4, 6)
HOLES = [(3.5, 3.5), (28.5, 3.5), (28.5, 22.5), (3.5, 22.5)]


def fixed_points(points):
    ops = []
    for i, (x, y) in enumerate(points, 1):
        ops.append({"op": "add", "id": f"p{i}", "type": "point", "at": [f"{x} mm", f"{y} mm"]})
    for i in range(1, len(points) + 1):
        ops.append({"op": "add", "type": "fix", "a": f"p{i}"})
    return ops


def rectangle(x0, y0, x1, y1):
    ops = fixed_points([(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    for i in range(1, 5):
        ops.append({"op": "add", "id": f"l{i}", "type": "line",
                    "start": f"p{i}", "end": f"p{i % 4 + 1}"})
    return ops


def blank(p):
    b = p.part("blank")
    p.add(b, "box", "b", {"x": 32, "y": 26, "z": 1.6})
    p.add(b, "box", "notch", {"x": 4, "y": 6, "z": 4}, ((-1, 10, -1), Z, X), operation="cut")
    holes = p.sketch(b, fixed_points(HOLES), fid="holes", place=((0, 0, 1.6), Z, X))
    p.add(b, "hole", "h", sketch=holes, point=["p1", "p2", "p3", "p4"], diameter="3.2 mm",
          depth="through_all")
    corner = p.edges(b, "b", lambda e: e["curve"]["type"] == "line"
                     and abs(e["curve"]["dir"][2]) > 0.5
                     and abs(e["curve"]["origin"][0] - 0.032) < 1e-9
                     and abs(e["curve"]["origin"][1] - 0.026) < 1e-9)
    p.add(b, "fillet", "round", radius="2 mm", edge=corner)
    p.sketch(b, rectangle(13, 11, 19, 15), fid="lid", place=((0, 0, 1.6), Z, X))


def base(p):
    b = p.part("base")
    p.block(b, "shell", (40, 34, 19), (20, 17, 9.5), Z, X)
    p.block(b, "cavity", (36, 30, 17), (20, 17, 10.5), Z, X, operation="cut")
    for i, (x, y) in enumerate(HOLES, 1):
        at = (BOARD_AT[0] + x, BOARD_AT[1] + y, 2)
        p.add(b, "cylinder", f"standoff-{i}", {"radius": 3, "height": 4}, (at, Z, X),
              operation="join")


def lid(p):
    b = p.part("lid")
    p.block(b, "plate", (40, 34, 2), (20, 17, 1), Z, X)
    # Over the blank's `lid` sketch (x 13-19, y 11-15 on the board), down
    # to 10.1 mm in the enclosure: 2.5 mm over the board's top.
    p.block(b, "boss", (6, 4, 8.9), (20, 17, -4.45), Z, X, operation="join")


def build(p):
    p.run("init", "--unit", "mm", "--no-agents-md")
    blank(p)
    base(p)
    lid(p)
    a = p.part("enclosure", assembly=True)
    p.add(a, "instance", "base", of="base", fixed=True)
    p.add(a, "instance", "board", of="blank", fixed=True,
          origin=",".join(f"{c}mm" for c in BOARD_AT))
    p.add(a, "instance", "lid", of="lid", fixed=True, origin="0mm,0mm,19mm")


if __name__ == "__main__":
    main(build)
