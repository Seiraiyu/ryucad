"""The flat-pack card (#1734, ryucad 55): a 140 x 100 x 2 mm card with a
raised banner strip carrying MERRY CHRISTMAS in raised Inter lettering,
and a part number engraved in its corner in Inter SemiBold. Through
ryucad's CLI only; see model.py.
"""

import os
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from model import main  # noqa: E402

Z = (0, 0, 1)
X = (1, 0, 0)

CARD = (140, 100, 2)
BANNER = (120, 16, 1)


def text(**fields):
    """One sketch edit op adding a text."""
    return [dict({"op": "add", "type": "text"}, **fields)]


def build(p):
    p.run("init", "--unit", "mm", "--no-agents-md")
    c = p.part("card")
    p.add(c, "box", "card", {"x": CARD[0], "y": CARD[1], "z": CARD[2]})
    p.add(c, "box", "banner", {"x": BANNER[0], "y": BANNER[1], "z": BANNER[2]},
          (((CARD[0] - BANNER[0]) / 2, 72, CARD[2]), Z, X),
          operation="join", target="card")
    top = CARD[2] + BANNER[2]
    greeting = p.sketch(c, text(text="MERRY CHRISTMAS", height="7 mm",
                                at=[CARD[0] / 2, 80], align="center", valign="middle"),
                        fid="greeting", place=((0, 0, top), Z, X))
    p.add(c, "extrude", "lettering", sketch=greeting, length="0.8 mm",
          operation="join", target="card")
    number = p.sketch(c, text(text="FP-1734 REV A", height="3 mm",
                              at=[CARD[0] - 5, 5], align="end", font="Inter SemiBold"),
                      fid="number", place=((0, 0, CARD[2]), Z, X))
    p.add(c, "extrude", "engraving", sketch=number, length="0.4 mm",
          operation="cut", target="card", reverse=True)


main(build)
