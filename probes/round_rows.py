"""Rows judged so far; writes round.json. raw = findings, folded = causes."""
import json, os
rows = []
def r(part, check, verdict, value=None, limit=None, raw=1, folded=1, reported="", evidence=""):
    rows.append(dict(part=part, check=check, verdict=verdict, value=value, limit=limit, raw=raw, folded=folded, reported_today=reported, evidence=evidence))
G = "sheet-1/base"
r(G, "hole_to_bend", "fault", 3.1, "JLC 4.5 at T 1.5; generic 3.0 clears", 4, 1, "hole_edge_distance warning, limit 1 D, says face not bend", "check_sheet_metal.py: board nut holes")
r(G, "cutout_to_bend", "fault", 5.9, "JLC 6; generic 3.0 clears", 1, 1, "no", "check_sheet_metal.py: USB-C opening, 0.1 mm under")
for c in ("bend_radius", "flange_length", "flange_between_bends", "hole_diameter", "hole_to_edge", "sheet_stock"): r(G, c, "clear", evidence="check_sheet_metal.py")
r(G, "relief", "clear", evidence="relief.py: no material beside any bend's strip")
G = "sheet-1/cover"
r(G, "hole_to_bend", "fault", 3.3, "JLC 4.5 at T 1.5; generic 3.0 clears", 4, 1, "hole_edge_distance warning on 2 of 4, limit 1 D", "check_sheet_metal.py: side screw holes")
for c in ("bend_radius", "flange_length", "flange_between_bends", "cutout_to_bend", "hole_diameter", "hole_to_edge", "sheet_stock"): r(G, c, "clear", evidence="check_sheet_metal.py")
r(G, "relief", "clear", evidence="relief.py: no material beside any bend's strip")
CS = "check_sheet_metal.py"
G = "sheet-2/base"
r(G, "hole_to_bend", "fault", 3.9, "JLC 4.5 at T 1.5; generic 3.0 clears", 4, 1, "hole_edge_distance warning, limit 1 D, says face not bend", CS + ": floor nut holes")
for c in ("bend_radius", "flange_length", "flange_between_bends", "hole_diameter", "hole_to_edge", "sheet_stock"): r(G, c, "clear", evidence=CS)
r(G, "relief", "clear", evidence="relief.py, flange_profile.py: 3.3 mm notches at the back bend's ends")
G = "sheet-2/cover"
r(G, "hole_to_bend", "fault", 3.7, "JLC 4.5 at T 1.5; generic 3.0 clears", 4, 1, "no: 3.7 is over 1 D (3.6)", CS + ": side screw holes")
for c in ("bend_radius", "flange_length", "flange_between_bends", "cutout_to_bend", "hole_diameter", "hole_to_edge", "sheet_stock"): r(G, c, "clear", evidence=CS)
r(G, "relief", "clear", evidence="relief.py")
JW = "JLC3DP 1.5 for a part of 50 to 100 mm; generic 0.7"
r("print-1/body", "wall_thickness", "fault", 0.6, JW, 89, 4, "no (check.thin_wall is off or below)", "check_print.py: finger tips 0.6 (also under generic), snap pocket and plug webs 1.0, shelf, fence and webs 1.2, rounded corners 1.28")
r("print-1/lid", "wall_thickness", "fault", 0.9, JW, 166, 5, "no", "check_print.py: lip 0.9 at its lead-in and 1.3, grille webs 1.08, ribs and button 1.2, rounded corners 1.28, beside hooks and notch 1.41; generic clears")
for p in ("print-1/body", "print-1/lid"):
    for c in ("closed_cavities", "hole_diameter"): r(p, c, "clear", evidence="check_print.py")
    r(p, "overhang_angle", "not_applicable", evidence="PA12 powder needs no supports")
r("print-1/lid", "pin_diameter", "clear", evidence="check_print.py")
r("print-1/lid", "snap_thickness", "clear", 1.5, "JLC3DP 1.5 (says over 1.5)", evidence="by hand: notes.md, hooks 7 x 1.5; exactly at the limit")
r("print-1/lid", "fit_clearance", "clear", 0.3, "JLC3DP 0.2 apart", evidence="notes.md, agent's ryucad clearance: 0.3 fits; button slot 0.8 against 0.6 moving")
CC = "check_cnc.py"
G = "block-1/block"
r(G, "inner_corner_radius", "clear", 2.5, "JLC depth/10 + 0.5: 1.95 for the pocket, 3.7 for the outside corner; generic depth/5 (2.9 and 6.4) faults both", 5, 2, "no", CC + ": counted at fault on the generic profile only")
for c in ("hole_depth_ratio", "drill_diameter", "slot_width", "hole_bottom_angle"): r(G, c, "clear", evidence=CC)
r(G, "thread_depth", "clear", 2.8, "3 D nominal", evidence=CC + "; plain hole left 2 mm and 3 mm, over 0.5 D")
r(G, "wall_thickness", "clear", 1.5, "JLC 0.5 least, 0.8 advised", evidence=CC + ": beside the upper motor holes")
r(G, "tool_reach", "clear", evidence="by hand: pocket R2.5 takes a 5 mm tool 14.5 mm down (JLC 4 mm tool reaches 20); 32 mm corner R4 takes an 8 mm tool (40)")
G = "block-1/cover"
for c in ("hole_depth_ratio", "drill_diameter"): r(G, c, "clear", evidence=CC)
r(G, "wall_thickness", "clear", 0.6, "JLC 0.5 least; 0.8 advised faults", 8, 1, "no", CC + ": countersinks near the plate's edge")
if __name__ == "__main__":
    json.dump({"schema": 1, "ryucad": "0.13.4", "rows": rows}, open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "round.json"), "w"), indent=1); print(len(rows))
