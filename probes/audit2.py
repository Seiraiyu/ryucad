"""Distances between a feature's opposite parallel faces, and planes' places, from `inspect` alone."""
import math, os, sys
sys.dont_write_bytecode = True; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
P = sys.argv[1]
for part, feat in [("block-bad", "slot"), ("block-good", "slot"), ("wall-bad", "rib"), ("wall-good", "rib"), ("reach-bad", "slot"), ("reach-bad", "under"), ("reach-good", "slot"), ("reach-good", "under"), ("reach-bad", "pocket"), ("reach-good", "pocket"), ("sheet-bad", "slot"), ("sheet-good", "slot"), ("sheet-bad", "lip"), ("sheet-good", "lip"), ("wall-bad", "rim"), ("wall-good", "rim")]:
    for s in solids(P, part):
        rows = {}
        for f, d in s.faces.items():
            n = s.normal(f)
            if n and d.get("origin", {}).get("feature") == feat:
                c = s.corners(f); rows.setdefault(tuple(round(abs(x), 6) for x in n), []).append((round(min(dot(p, n) for p in c), 4), tuple(round(x, 3) + 0.0 for x in n)))
        print(part, feat, {k: sorted(v) for k, v in rows.items()})
for part in ("sheet-bad", "sheet-good"):
    for cmd in ("sheet", "flat"):
        r = ask(P, cmd, part); s = json.dumps(r)
        import re
        print(part, cmd, [x for x in re.findall(r'"(?:radius|length|outer_length|flange_length|thickness|angle)[a-z_]*": [^,}]*', s)][:14])
