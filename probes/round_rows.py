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
r("print-1/lid", "snap_thickness", "cannot_say", 1.5, "JLC3DP over 1.5", evidence="by hand: notes.md, hooks 7 x 1.5, exactly at the limit")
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
G = "block-2/block"
r(G, "inner_corner_radius", "clear", 2.5, "JLC 1.95 for the pocket, 3.7 for the outside corners; generic depth/5 (2.9 and 6.4) faults both", 7, 2, "no", CC + ": counted at fault on the generic profile only")
r(G, "hole_depth_ratio", "clear", 11.1, "JLC gives none; generic 10 faults it", 1, 1, "no", CC + ": the gallery, 44.5 deep and 4 across; the agent's notes say 11:1")
for c in ("drill_diameter", "slot_width", "thread_depth"): r(G, c, "clear", evidence=CC)
r(G, "hole_bottom_angle", "not_applicable", 180, evidence="the motor pilot, a flat counterbore by design; the rule must leave pilots out")
r(G, "wall_thickness", "clear", 1.5, "JLC 0.5 least, 0.8 advised", evidence=CC)
r(G, "tool_reach", "clear", evidence="by hand: pocket R2.5 takes a 5 mm tool 16.5 mm down; R4 corners take an 8 mm tool (40)")
G = "block-2/cover"
for c in ("hole_depth_ratio", "drill_diameter"): r(G, c, "clear", evidence=CC)
r(G, "wall_thickness", "clear", 0.65, "JLC 0.5 least; 0.8 advised faults", 4, 1, "no", CC + ": countersinks near the plate's edge")
CP = "check_print.py"
r("print-2/housing-body", "wall_thickness", "fault", 0.3, JW, 160, 5, "no", CP + ": clip tips 0.3 (also under generic), post flats 0.85, catches and USB recess 1.0, ribs and low walls 1.2, rounded corners 1.24 to 1.41")
r("print-2/housing-lid", "wall_thickness", "fault", 0.6, JW, 147, 5, "no", CP + ": beside the stop post 0.6 (also under generic), notch and stop 1.0 to 1.1, grille, ribs and lip 1.2, rounded corners 1.36, beside hooks 1.48")
for p in ("print-2/housing-body", "print-2/housing-lid"):
    for c in ("closed_cavities", "hole_diameter"): r(p, c, "clear", evidence=CP)
    r(p, "overhang_angle", "not_applicable", evidence="PA12 powder needs no supports")
r("print-2/housing-lid", "pin_diameter", "clear", evidence=CP)
r("print-2/housing-lid", "snap_thickness", "clear", 1.6, "JLC3DP over 1.5", evidence="by hand: notes.md, hooks 7 x 1.6")
r("print-2/housing-lid", "fit_clearance", "clear", 0.25, "JLC3DP 0.2 apart, 0.6 moving", evidence="by hand: notes.md, lip gap 0.25, button slot 0.8")
for g in ("sheet-1/base", "sheet-1/cover", "sheet-2/base", "sheet-2/cover"): r(g, "flat_overlap", "clear", evidence="flat.get answers")
CO = "corpus, ryucad 0.13.3; "
r("gearbox/housing", "inner_corner_radius", "fault", 0, "JLC 11.9, generic 22.8 at 114 mm deep", 4, 1, "no", CO + CC + ": the cavity's upright corners are sharp")
r("gearbox/housing", "wall_thickness", "clear", 0.5, "JLC 0.5 least; 0.8 advised faults", 72, 1, "no: check.thin_wall is off", CO + CC + ": bolt holes near the shell")
r("radial-engine/cyl-1", "slot_width", "fault", 0.8, "JLC 2 for milling", 37, 1, "no", CO + CC + ": cooling fins; a lathe cuts them, so the rule needs to know turning")
r("infill-bracket/bracket", "closed_cavities", "fault", 1, "powder needs a way out", 1, 1, "no", CO + CP + ": a fault for powder, meant for filament")
if __name__ == "__main__":
    json.dump({"schema": 1, "ryucad": "0.13.4", "rows": rows}, open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "round.json"), "w"), indent=1); print(len(rows))
