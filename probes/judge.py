"""usage: judge.py <project> <process> <part>...  prints per part and check: faults by profile, and the worst value."""
import sys, os, json, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check_sheet_metal, check_cnc, check_print
from common import *
P = {"sheet_metal": check_sheet_metal, "cnc": check_cnc, "print": check_print}
project, process = sys.argv[1:3]; out = []
for part in sys.argv[3:]:
    t = time.time()
    try: fs = P[process].run(project, part)
    except Exception as e: print(part, "ERROR", type(e).__name__, str(e)[:300]); continue
    by = {}
    for f in fs: by.setdefault(f["check"], []).append(f)
    for c, g in by.items():
        bad = faults(g); say = [f for f in g if f["value"] is None]
        print(f"{os.path.basename(project)}/{part} {process} {c}: {len(g)} measured, {len(bad)} at fault, {len(say)} cannot say" + (f"; values {sorted(set(round(f['value'],3) for f in bad))[:8]}; e.g. {json.dumps(bad[0])[:330]}" if bad else ""))
    out += fs
    print(f"  ({part}: {time.time()-t:.1f} s)")
json.dump(out, open(f"/home/stonelyd/.coxswain/worktrees/01MAZNB44E11W96EWQF05KMGM0/scratch/mfg/judged-{os.path.basename(project)}-{process}.json", "w"), indent=1)
