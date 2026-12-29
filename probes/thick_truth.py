"""Task 2's table: which seeded places are thin at each limit, to 0.001 mm, nothing open. python3 -I thick_truth.py <mfg_thick> <bodies>"""
import json, subprocess, sys
exe, d = sys.argv[1:3]
def where(p):
    x, y, z = p["at"][0]
    if z <= 5.01: return "plate"
    if y < 11 and x < 26: return "rib"
    if y < 11: return "pin"
    return "wedge"
want = {("bad",.5):{"rib":.4,"wedge":0},("bad",1):{"rib":.4,"pin":.6,"wedge":0},("bad",3):{"rib":.4,"pin":.6,"wedge":0},
        ("good",.5):{},("good",1):{},("good",3):{"rib":2}}
def run(threads, tw, bytes_=None):
    return subprocess.run([exe, str(threads), "20", "0.5,1,3", f"{d}/mfg.wall-{tw}.step"], capture_output=True, text=True, env={"BYTES":"1"}).stdout
ok = True
for tw in ("bad", "good"):
    one, eight = run(1, tw), run(8, tw)
    same = one == eight and one != ""
    for l in one.splitlines():
        r = json.loads(l)
        got = {where(p): p for p in r["places"]}
        w = want[tw, r["limit"]]
        good = same and set(got) == set(w) and len(r["places"]) == len(w) and r["open_area"] == 0 and all(p["mid"] == "Inside" for p in got.values()) \
            and all(abs(got[k]["mm"] - v) < 1e-3 for k, v in w.items() if v)
        ok &= good
        print("ok  " if good else "FAIL", tw, r["limit"], {k: p["mm"] for k, p in got.items()}, "same bytes" if same else "BYTES DIFFER", [p["mid"] for p in got.values()])
sys.exit(not ok)
