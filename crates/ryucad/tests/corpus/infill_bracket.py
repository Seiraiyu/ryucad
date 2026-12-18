"""The infill bracket (ryufield 1, design 1480's gate): a 60 x 40 x 20 mm
bracket shelled to a 1.2 mm skin, filled with a gyroid of 8 mm cells and
0.6 mm walls reaching halfway into the skin, kept 2 mm off four solid
bosses bored for M4. The bosses stay B-rep; the infill is a field body
beside the bracket in one part. Through ryucad's CLI only; see model.py.
"""

import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from model import main  # noqa: E402

Z = (0, 0, 1)
X = (1, 0, 0)

SIZE = (60, 40, 20)
BOSSES = [(8, 8), (52, 8), (52, 32), (8, 32)]


def build(p):
    p.run("init", "--unit", "mm", "--no-agents-md")
    b = p.part("bracket")
    p.add(b, "box", "bracket", {"x": SIZE[0], "y": SIZE[1], "z": SIZE[2]})
    for i, (x, y) in enumerate(BOSSES, 1):
        flags = {} if i == 1 else {"operation": "join", "target": "bosses"}
        p.add(b, "cylinder", "bosses" if i == 1 else f"boss-{i}",
              {"radius": 4, "height": SIZE[2]}, ((x, y, 0), Z, X), **flags)
    p.add(b, "field", "infill", tpms="gyroid", cell="8mm", thickness="0.6mm",
          fill="bracket", skin="1.2mm", keep_out="bosses", clearance="2mm",
          resolution="0.2mm")
    p.add(b, "shell", "skin", target="bracket", thickness="1.2mm")
    p.add(b, "boolean", "mount", op="unite", target="bracket", tool="bosses")
    for i, (x, y) in enumerate(BOSSES, 1):
        p.add(b, "cylinder", f"bore-{i}", {"radius": 2.25, "height": SIZE[2] + 2},
              ((x, y, -1), Z, X), operation="cut", target="bracket")


main(build)
