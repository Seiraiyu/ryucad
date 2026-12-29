"""Every figure in the 0.B report that comes from the result files, worked out again. python3 -I report_check.py <report.md>"""
import json, os, sys
h = os.path.dirname(os.path.abspath(__file__)) + "/"; t = open(sys.argv[1]).read()
T, R = json.load(open(h + "thickness.json")), json.load(open(h + "reach.json")); B = [json.loads(l) for l in open(h + "baseline.jsonl")]
N = [r for r in R if r["body"].startswith("nist")]; O = [r for r in R if r not in N]; words = "zero one two three four five six seven eight nine ten".split()
slow = [r for r in T if r["cpu"] > r["check_cpu"]]; w = max(T, key=lambda r: r["cpu"]); f7 = next(r for r in R if "ftc_07" in r["body"])
old = lambda b: max(x["cpu"] for r in B if r["body"] == b for k, x in r.items() if k.startswith("thin_"))
say = {"bodies": (len({(r["body"], r["i"]) for r in T}), "It ran on 49 bodies"), "rows": (len(T), "of 153 rows"), "slower": (len(slow), "75 of 153"), "over 1 s": (sum(r["cpu"] > 1 for r in slow), "18 of the 75"),
 "over 5 %": (sum(r["open_pct"] > 5 for r in T), "all but one of 153"), "worst": ((w["cpu"], w["check_cpu"], w["body"], w["limit"]), "20.7 CPU seconds against 1.2"), "ftc_11": ([(r["open_pct"], r["cpu"]) for r in T if "ftc_11" in r["body"] and r["limit"] == 3], "8.9 % undecided"),
 "nist thin": (sum(r["n"] > 0 and r["limit"] == 3 for r in T if r["group"] == "nist"), "Nine NIST bodies"), "seeded open": (max(r["open_pct"] for r in T if r["group"] == "seeded"), "Nothing undecided"),
 "nist slow": (sum(r["s"] > 5 for r in N), "eight of ten"), "nist open": ([(r["body"], r["open_pct"]) for r in N if r["open_pct"] > 5], "7.7 %"), "others open": (sum(r["open_pct"] > 5 for r in O), f"Five of the other {len(O)}"),
 "propeller, exhaust": ([r["open_pct"] for r in R if r["body"] in ("engine.propeller", "engine.exhaust")], "30 % and the exhaust pipe 17 %"), "ftc_07": ((f7["cpu"], f7["cpu"] / 4), "232 CPU seconds, so 58 s"),
 "blocks": ([(r["s"], r["open_pct"]) for r in R if r["body"].startswith("round-block")], "1 to 3.2 seconds"), "old search on block-1": (old("round-block1.block"), "under a second there"), "old search worst": (max(old(r["body"]) for r in B), "at most 7.4 CPU"),
 "over 5 % at 30 deg": (sum((r["open30"] or 0) > 5 for r in T), "three rows pass 5 %"), "same bytes": (all(r["same_bytes"] for r in T), "Same bytes")}
bad = 0
for k, (v, s) in say.items(): ok = s in t; bad += not ok; print("ok " if ok else "MISSING", k, v, "|", s)
sys.exit(bad)
