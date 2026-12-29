#!/usr/bin/env python3
"""ryumfg 0.A: writes catalogue.json. Values are facts read from public pages on the date given.
A generic limit is the one at which at least two shops call a part at fault; `shops` holds the range."""
import json
D = "2026-12-28"
JS = "https://jlccnc.com/help/article/sheet-metal-fabrication-guidelines"
JB = "https://rs.jlccnc.com/static/image/help-center/sheet-metal/Bending-Design-Constraints.png"
JC = "https://jlccnc.com/help/article/CNC-Machining-Design-Guideline"
J3 = "https://jlc3dp.com/help/article/3D-Printing-Design-Guideline"
JM = "https://jlc3dp.com/capabilities/3d-printing-service/multi-jet-fusion"
PS = "https://www.protolabs.com/services/sheet-metal-fabrication/design-guidelines/"
XB = "https://xometry.pro/en/articles/sheet-metal-bending-design-tips/"
XQ = "https://xometry.pro/en/3d-printing-design-guide/quick-guide/"
HS = "https://www.hubs.com/guides/sheet-metal-fabrication/"
HC = "https://www.hubs.com/knowledge-base/how-design-parts-cnc-machining/"
HF = "https://www.hubs.com/knowledge-base/how-design-parts-fdm-3d-printing/"
H3 = "https://www.hubs.com/knowledge-base/how-design-parts-sls-3d-printing/"
SC = "https://sendcutsend.com/guidelines/cnc-machining/"
SB = "https://sendcutsend.com/blog/guide-to-designing-bend-reliefs/"
SG = "https://sendcutsend.com/guidelines/sheet-cutting/"
T = ["0.5", "0.8", "1", "1.2", "1.5", "2", "2.5", "3", "4", "5", "6"]
tab = lambda *v: dict(zip(T, v))
def src(shop, value, url): return {"shop": shop, "value": value, "url": url, "read": D}
rows = []
def add(process, check, measures, cls, uses, severity, first=True, limits=None, generic=None, intent=None, shops=(), note=None):
    r = {"check": check, "process": process, "measures": measures, "class": cls, "uses": uses, "severity": severity, "first_set": first}
    for k, v in (("limits", limits), ("generic", generic), ("intent", intent), ("note", note)):
        if v is not None: r[k] = v
    r["shops"] = list(shops)
    rows.append(r)
S, C, A = "sheet_metal", "cnc", "print"
add(S, "bend_radius", "inner radius of each bend", "rule", "sheet.get", "warning",
    limits={"jlccnc": tab(.7, None, .8, .8, 1.25, 1.7, 2.5, 3, 4, 5, 6)}, generic="1 T", intent="material",
    shops=[src("JLCCNC", "outer radius fixed by thickness (1.8 mm at 1, 3.7 at 2, 6 at 3); inner radius is that less T", JS), src("Xometry", "1 T ductile, 1.5 T harder", XB), src("Hubs", "1 T", HS)],
    note="JLC bends at its own radius whatever the model says; a different radius changes the part's size")
add(S, "flange_length", "outer length of the flat beyond a bend", "rule", "flat.get", "error",
    limits={"jlccnc": tab(3.5, 3.8, 3.8, 5, 6, 8, 10, 13, 18, 23, 28)}, generic="4 T",
    shops=[src("JLCCNC", "8 mm at T 2 (table)", JB), src("Protolabs", "4 T", PS), src("Xometry", "4 T air bending", XB), src("Hubs", "2 T + R", HS)],
    note="JLC's table doesn't say where the length is measured from; taken as the outer length")
add(S, "flange_between_bends", "outer length of the flat between two bends", "rule", "flat.get", "error",
    limits={"jlccnc": tab(4.5, 5, 5.5, 6.5, 8.5, 10, 12, 19, 26, 33, 40)},
    shops=[src("JLCCNC", "10 mm at T 2 (table, second bend)", JB)])
add(S, "hole_to_bend", "edge of a round hole to the bend's tangent line", "rule", "flat.get", "error",
    limits={"jlccnc": tab(2.6, 3.3, 3.3, 3.6, 4.5, 6, 7.5, 9, 12, 15, 18)}, generic="2 T",
    shops=[src("JLCCNC", "6 mm at T 2 (table)", JB), src("Xometry", "2.5 T", XB), src("Hubs", "2 T from the bend's start", HS)])
add(S, "cutout_to_bend", "edge of any other opening to the bend's tangent line", "rule", "flat.get", "error",
    limits={"jlccnc": tab(3.5, 3.8, 3.8, 5, 6, 8, 10, 13, 18, 23, 28)}, generic="2 T",
    shops=[src("JLCCNC", "8 mm at T 2 (table, square hole)", JB), src("Xometry", "4 T for slots", XB), src("Hubs", "2 T for features", HS)])
add(S, "hole_diameter", "smallest round hole", "rule", "flat.get", "error", limits={"jlccnc": "max(0.5 T, 1 mm)"}, generic="1 T",
    shops=[src("JLCCNC", "0.5 T and 1 mm", JS), src("Protolabs", "1 T", PS), src("Hubs", "1 T", HS), src("SendCutSend", "0.5 T laser", SG)])
add(S, "hole_spacing", "between the edges of two openings", "rule", "flat.get", "error", limits={"jlccnc": "1 mm"},
    shops=[src("JLCCNC", "1 mm", JS), src("Hubs", "2 T", HS)])
add(S, "hole_to_edge", "opening to the outline", "rule", "flat.get", "warning", generic="1 T",
    shops=[src("Xometry", "1.5 T", XB), src("Hubs", "1 T", HS)])
add(S, "relief", "width and depth of the notch at a bend's end", "rule", "flat.get", "warning", generic="width 1 T, depth R + 0.5 T",
    shops=[src("Xometry", "width 1 T, depth R + 0.5 T", XB), src("Hubs", "width 1 T", HS), src("SendCutSend", "width 0.5 T, depth T + R + 0.5 mm", SB)],
    note="needs the notch recognized on the outline")
add(S, "channel_width", "inner width of a U", "rule", "sheet.get", "error", limits={"jlccnc": {"1": 12, "2": 12, "3": 18, "4": 20, "5": 23, "6": 25}},
    shops=[src("JLCCNC", "12 mm at T 1 and 2, 18 at 3", JS)])
add(S, "sheet_stock", "thickness is one the shop holds; longest side of the flat", "rule", "flat.get", "error", limits={"jlccnc": {"thickness": T, "longest_mm": 800}}, intent="material",
    shops=[src("JLCCNC", "0.5 to 6 mm in 11 sizes; 800 mm", "https://jlccnc.com/sheet-metal-fabrication")])
add(S, "form_distance", "a form to a bend, edge, hole or form", "rule", "forms.list", "warning", first=False, note="measured today; no source found")
add(S, "flat_overlap", "the flat overlaps itself", "now", "flat.get refuses it", "error", note="geometry, no threshold")
add(C, "inner_corner_radius", "radius of an upright inner corner against its depth", "rule", "blends.get, inspect", "error",
    limits={"jlccnc": "depth / 10 + 0.5 mm; 0.5 mm only to 3 mm deep"}, generic="depth / 5",
    shops=[src("JLCCNC", "H/10 + 0.5 mm", JC), src("SendCutSend", "H/5, at least 1.6 mm", SC), src("Hubs", "H/3", HC)],
    note="a sharp corner whose floor is also a wall's end is a fault from any direction; a sharp corner of a through opening needs tool access to judge")
add(C, "hole_depth_ratio", "drilled depth against diameter", "rule", "holes.list", "warning", generic="10 D",
    shops=[src("Hubs", "4 D advised, 10 D typical", HC), src("SendCutSend", "8 D", SC)])
add(C, "hole_bottom_angle", "a blind hole with a flat bottom", "rule", "holes.list", "info", first=False, shops=[src("Hubs", "drilled holes end in a cone; flat ones are milled", HC)], note="a cost, not a fault: an end mill makes it")
add(C, "drill_diameter", "smallest hole", "rule", "holes.list", "error", generic="1.6 mm",
    shops=[src("SendCutSend", "1.6 mm", SC), src("Hubs", "2.5 mm advised", HC)])
add(C, "thread_depth", "thread length, and plain hole left below it", "rule", "holes.list", "warning", limits={"jlccnc": "thread at most 3 D; 0.5 D plain below"}, generic="3 D",
    shops=[src("JLCCNC", "3 D; 0.5 D below", JC), src("Hubs", "3 D advised; 1.5 D below under M6", HC)])
add(C, "slot_width", "narrowest gap between walls", "rule", "thin (kind gap)", "error", limits={"jlccnc": "2 mm"},
    shops=[src("JLCCNC", "smallest listed tool 2 mm", JC), src("SendCutSend", "3.2 mm", SC)])
add(C, "slot_depth_ratio", "depth against width", "query", "depth needs tool access", "warning", limits={"jlccnc": "5 x tool"}, shops=[src("JLCCNC", "5 x tool diameter", JC), src("Hubs", "4 x width advised", HC)])
add(C, "wall_thickness", "thinnest wall", "query", "certified thickness", "error", limits={"jlccnc": {"metal": .5, "metal_advised": .8, "plastic": 1, "plastic_advised": 1.5}}, generic={"metal": .5, "metal_advised": .8}, intent="material",
    shops=[src("JLCCNC", "metal 0.8 advised, 0.5 least; plastic 1.5, 1", JC), src("Hubs", "the same", HC)])
add(C, "tool_reach", "faces no tool reaches from the setups", "query", "tool access", "error", limits={"jlccnc": {"2": 10, "3": 15, "4": 20, "6": 30, "8": 40, "10": 50, "12": 60}}, intent="setups",
    shops=[src("JLCCNC", "greatest length per tool diameter", JC)])
add(A, "wall_thickness", "thinnest wall, against the part's size", "query", "certified thickness", "error", limits={"jlc3dp": {"5": 1, "10": 1.2, "50": 1.5, "100": 2, "200": 2}}, generic="0.7 mm",
    shops=[src("JLC3DP", "PA12 MJF 1 to 2 mm by size", J3), src("Xometry", "0.7 mm, 1.5 advised", XQ)], intent="material")
add(A, "pin_diameter", "thinnest free-standing column", "rule", "inspect", "error", limits={"jlc3dp": "2 mm"}, generic="0.8 mm",
    shops=[src("JLC3DP", "2 mm", J3), src("Hubs", "0.8 mm", H3), src("Xometry", "0.5 mm, 1.5 advised", XQ)])
add(A, "snap_thickness", "hooks and other projections", "query", "certified thickness", "error", limits={"jlc3dp": "1.5 mm"}, shops=[src("JLC3DP", "over 1.5 mm", J3)])
add(A, "hole_diameter", "smallest hole", "rule", "inspect", "error", limits={"jlc3dp": "1.5 mm"}, generic="0.8 mm",
    shops=[src("JLC3DP", "1.5 mm", J3), src("Hubs", "1.5 mm", H3), src("Xometry", "0.8 mm, 1.5 advised", XQ)])
add(A, "closed_cavities", "voids with no way out for powder", "rule", "inspect", "error", limits={"jlc3dp": "a hole of 3 mm, 5 advised"}, generic="a hole of 3.5 mm",
    shops=[src("JLC3DP", "3 mm, 5 advised", JM), src("Hubs", "3.5 mm", H3), src("Xometry", "two of 5 mm", "https://xometry.pro/en/articles/mjf-design-guidelines/")])
add(A, "fit_clearance", "gap between parts printed apart, or moving", "rule", "clearance.get", "warning", limits={"jlc3dp": "0.2 mm apart, 0.6 mm moving"}, intent="which pairs move",
    shops=[src("JLC3DP", "0.2 to 0.4 assembled, 0.6 moving", J3), src("Xometry", "0.4 assembled, 0.7 moving", XQ)])
add(A, "printed_thread", "smallest printed thread", "rule", "holes.list", "warning", limits={"jlc3dp": "M6"}, shops=[src("JLC3DP", "M6", J3)])
add(A, "overhang_angle", "a face's angle from horizontal, facing down", "rule", "inspect (planes, cones)", "warning", generic="45 degrees, filament only", intent="build direction, process",
    shops=[src("Hubs", "45 degrees", HF), src("Xometry", "45 degrees", XQ)], note="powder processes such as PA12 MJF need no support: JLC says so")
for p, names in (("molding", [("draft", "rule"), ("wall_uniformity", "query"), ("undercut", "query"), ("rib_ratio", "query"), ("boss_wall", "query"), ("inner_corner", "rule"), ("parting_line", "query")]),
                 ("assembly", [("part_count", "now"), ("fastener_variety", "now"), ("insertion_direction", "query"), ("fastener_tool_access", "query"), ("symmetry", "query")])):
    for n, c in names:
        rows.append({"check": n, "process": p, "class": c, "first_set": False})
for r in rows:
    if r["first_set"]:
        assert r["class"] in ("now", "rule", "query"), r
        assert r["shops"] or "geometry" in r.get("note", ""), r["check"]
        assert all(s["url"].startswith("https://") and s["read"] for s in r["shops"]), r
json.dump({"schema": 1, "checks": rows}, open(__file__.replace("catalogue.py", "catalogue.json"), "w"), indent=1, sort_keys=True)
import collections
print(collections.Counter((r["process"], r["class"]) for r in rows if r["first_set"]))
