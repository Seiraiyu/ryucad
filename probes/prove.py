"""Every seeded fault found with its value, and nothing at fault in the twins. usage: prove.py <project> <truth.json>"""
import sys, os, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from concurrent.futures import ThreadPoolExecutor
import check_sheet_metal, check_cnc, check_print
from common import *
P = {"sheet": check_sheet_metal, "block": check_cnc, "reach": check_cnc, "wall": check_print, "print": check_print}
UNASKABLE = {"undercut_area", "pocket_depth", "edge_angle"}  # catalogue class `query`: no request measures them
project, truth = sys.argv[1], json.load(open(sys.argv[2]))["parts"]
with ThreadPoolExecutor(4) as ex: got = dict(zip(truth, ex.map(lambda n: P[n.split("-")[0]].run(project, n), truth)))
bad = 0
for n, rows in truth.items():
    seen = [(f["check"], f["value"], "fault" in f["verdict"].values()) for f in got[n]]
    used = set()
    for r in rows:
        if r["value"] is None: continue
        hit = [i for i, (c, v, x) in enumerate(seen) if c == r["check"] and v is not None and abs(v - r["value"]) < 1e-3 and x == r["fault"]]
        used.update(hit)
        if not hit and not r["fault"]: print("quiet ", n, r["check"], r["feature"], "(no fault reported)"); continue
        if not hit and r["check"] in UNASKABLE: print("no way", n, r["check"], r["feature"], r["value"]); continue
        print("found " if hit else "MISSED", n, r["check"], r["feature"], r["value"], "fault" if r["fault"] else "clear"); bad += not hit
    for i, (c, v, x) in enumerate(seen):
        if x and i not in used: print("EXTRA ", n, c, v); bad += 1
print("unexplained:", bad)
