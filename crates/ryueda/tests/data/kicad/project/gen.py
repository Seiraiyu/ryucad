#!/usr/bin/env python3
"""Writes ryueda's design-import fixture: a KiCad 9 project of three sheet
files (one placed twice), and ryu_demo.nets, the nets it is drawn to have
(one line per net of two pins or more: `REF.PIN …`, sorted). Standard
library only; run from this folder: `python3 gen.py`. Every file here is
ours (written for ryueda's tests), none copied from KiCad's libraries."""

import uuid

NS = uuid.UUID("6f1a0e5c-5d1b-4b8e-9a35-0d7c7f1b2a90")


def uid(name):
    return str(uuid.uuid5(NS, name))


ROOT = uid("root")
SHEET_A, SHEET_B, SHEET_P = uid("sheet-a"), uid("sheet-b"), uid("sheet-p")

R_SYM = """	(symbol "Ryu_Test:R"
		(pin_numbers (hide yes))
		(exclude_from_sim no) (in_bom yes) (on_board yes)
		(property "Reference" "R" (at 2.032 0 90) (effects (font (size 1.27 1.27))))
		(property "Value" "R" (at 0 0 90) (effects (font (size 1.27 1.27))))
		(property "Footprint" "Ryu_Test:R_0402" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Datasheet" "~" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(symbol "R_0_1"
			(rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
		(symbol "R_1_1"
			(pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
			(pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))
		(embedded_fonts no))
"""


def power_sym(name, pin_type="power_in", hidden=True):
    hide = " (hide yes)" if hidden else ""
    return f"""	(symbol "power:{name}"
		(power)
		(pin_numbers (hide yes)) (pin_names (offset 0) (hide yes))
		(exclude_from_sim no) (in_bom yes) (on_board yes)
		(property "Reference" "#PWR" (at 0 -6.35 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Value" "{name}" (at 0 -3.81 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Datasheet" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(symbol "{name}_0_1"
			(polyline (pts (xy 0 0) (xy 0 -1.27)) (stroke (width 0) (type default)) (fill (type none))))
		(symbol "{name}_1_1"
			(pin {pin_type} line (at 0 0 270) (length 0){hide} (name "{name}" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))
		(embedded_fonts no))
"""


QUAD_SYM = """	(symbol "Ryu_Test:QUAD"
		(exclude_from_sim no) (in_bom yes) (on_board yes)
		(property "Reference" "U" (at 0 6.35 0) (effects (font (size 1.27 1.27))))
		(property "Value" "QUAD" (at 0 -6.35 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "Ryu_Test:SOIC-5" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Datasheet" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(property "Sim.Device" "SUBCKT" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
		(symbol "QUAD_0_1"
			(pin power_in line (at 0 7.62 270) (length 2.54) (hide yes) (name "VCC" (effects (font (size 1.27 1.27)))) (number "5" (effects (font (size 1.27 1.27))))))
		(symbol "QUAD_1_1"
			(rectangle (start -2.54 2.54) (end 2.54 -2.54) (stroke (width 0.254) (type default)) (fill (type background)))
			(pin input line (at -5.08 0 0) (length 2.54) (name "A" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
			(pin output line (at 5.08 0 180) (length 2.54) (name "Y" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))
		(symbol "QUAD_2_1"
			(rectangle (start -2.54 2.54) (end 2.54 -2.54) (stroke (width 0.254) (type default)) (fill (type background)))
			(pin input line (at -5.08 0 0) (length 2.54) (name "A" (effects (font (size 1.27 1.27)))) (number "3" (effects (font (size 1.27 1.27)))))
			(pin output line (at 5.08 0 180) (length 2.54) (name "Y" (effects (font (size 1.27 1.27)))) (number "4" (effects (font (size 1.27 1.27))))))
		(embedded_fonts no))
"""

# Pins in the symbol's frame (y up), by symbol and unit.
PINS = {
    "Ryu_Test:R": {1: {"1": (0, 3.81), "2": (0, -3.81)}},
    "Ryu_Test:QUAD": {1: {"1": (-5.08, 0), "2": (5.08, 0), "5": (0, 7.62)},
                      2: {"3": (-5.08, 0), "4": (5.08, 0), "5": (0, 7.62)}},
}


def place(at, angle, mirror, p):
    """A symbol point on the sheet (KiCad's y down): turned, then
    mirrored, as KiCad places it."""
    x, y = p[0], -p[1]
    for _ in range((angle // 90) % 4):
        x, y = y, -x
    if mirror == "x":
        y = -y
    elif mirror == "y":
        x = -x
    return (round(at[0] + x, 4), round(at[1] + y, 4))


def fmt(v):
    s = f"{v:.4f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


class Sheet:
    def __init__(self, name, file_uuid):
        self.name, self.uuid = name, file_uuid
        self.items = []
        self.pins = {}

    def symbol(self, lib, ref, value, at, angle=0, mirror=None, unit=1, paths=(), dnp=False, extra=""):
        u = uid(f"{self.name}:{ref}:{unit}")
        m = f" (mirror {mirror})" if mirror else ""
        inst = "".join(
            f' (path "{p}" (reference "{r}") (unit {unit}))' for p, r in paths)
        dnp_s = "yes" if dnp else "no"
        self.items.append(
            f'\t(symbol (lib_id "{lib}") (at {fmt(at[0])} {fmt(at[1])} {angle}){m} (unit {unit})\n'
            f'\t\t(exclude_from_sim no) (in_bom yes) (on_board yes) (dnp {dnp_s}) (uuid "{u}")\n'
            f'\t\t(property "Reference" "{ref}" (at {fmt(at[0] + 2.54)} {fmt(at[1])} 0) (effects (font (size 1.27 1.27))))\n'
            f'\t\t(property "Value" "{value}" (at {fmt(at[0] + 2.54)} {fmt(at[1] + 2.54)} 0) (effects (font (size 1.27 1.27))))\n'
            f'{extra}'
            f'\t\t(instances (project "ryu_demo"{inst})))\n')
        if lib in PINS:
            for num, p in PINS[lib][unit].items():
                self.pins[(ref, num)] = place(at, angle, mirror, p)
        return u

    def power(self, name, at, n):
        u = uid(f"{self.name}:pwr:{n}")
        self.items.append(
            f'\t(symbol (lib_id "power:{name}") (at {fmt(at[0])} {fmt(at[1])} 0) (unit 1)\n'
            f'\t\t(exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid "{u}")\n'
            f'\t\t(property "Reference" "#PWR0{n}" (at {fmt(at[0])} {fmt(at[1] + 6.35)} 0) (effects (font (size 1.27 1.27)) (hide yes)))\n'
            f'\t\t(property "Value" "{name}" (at {fmt(at[0])} {fmt(at[1] + 3.81)} 0) (effects (font (size 1.27 1.27))))\n'
            f'\t\t(instances (project "ryu_demo" (path "{self.path}" (reference "#PWR0{n}") (unit 1)))))\n')

    def wire(self, a, b):
        self.items.append(
            f'\t(wire (pts (xy {fmt(a[0])} {fmt(a[1])}) (xy {fmt(b[0])} {fmt(b[1])})) (stroke (width 0) (type default)) (uuid "{uid(f"{self.name}:w:{a}:{b}")}"))\n')

    def bus(self, a, b):
        self.items.append(
            f'\t(bus (pts (xy {fmt(a[0])} {fmt(a[1])}) (xy {fmt(b[0])} {fmt(b[1])})) (stroke (width 0) (type default)) (uuid "{uid(f"{self.name}:b:{a}")}"))\n')

    def label(self, kind, text, at, shape=None):
        sh = f" (shape {shape})" if shape else ""
        self.items.append(
            f'\t({kind} "{text}"{sh} (at {fmt(at[0])} {fmt(at[1])} 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "{uid(f"{self.name}:l:{text}:{at}")}"))\n')

    def no_connect(self, at):
        self.items.append(
            f'\t(no_connect (at {fmt(at[0])} {fmt(at[1])}) (uuid "{uid(f"{self.name}:nc:{at}")}"))\n')

    def sheet(self, name, file, at, size, pins, sheet_uuid, page):
        ps = "".join(
            f'\t\t(pin "{n}" {shape} (at {fmt(p[0])} {fmt(p[1])} 180) (uuid "{uid(f"{sheet_uuid}:{n}")}") (effects (font (size 1.27 1.27)) (justify left)))\n'
            for n, shape, p in pins)
        self.items.append(
            f'\t(sheet (at {fmt(at[0])} {fmt(at[1])}) (size {fmt(size[0])} {fmt(size[1])}) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)\n'
            f'\t\t(stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0.0000)) (uuid "{sheet_uuid}")\n'
            f'\t\t(property "Sheetname" "{name}" (at {fmt(at[0])} {fmt(at[1] - 0.7)} 0) (effects (font (size 1.27 1.27)) (justify left bottom)))\n'
            f'\t\t(property "Sheetfile" "{file}" (at {fmt(at[0])} {fmt(at[1] + size[1] + 0.6)} 0) (effects (font (size 1.27 1.27)) (justify left top)))\n'
            f'{ps}'
            f'\t\t(instances (project "ryu_demo" (path "/{ROOT}" (page "{page}")))))\n')

    def text(self, libs, root=False):
        tail = '\t(sheet_instances (path "/" (page "1")))\n' if root else ""
        return ("(kicad_sch\n\t(version 20250114)\n\t(generator \"ryueda_tests\")\n\t(generator_version \"9.0\")\n"
                f'\t(uuid "{self.uuid}")\n\t(paper "A4")\n\t(lib_symbols\n{"".join(libs)}\t)\n'
                + "".join(self.items) + tail + "\t(embedded_fonts no)\n)\n")


nets = []


def net(*pins):
    nets.append(sorted(pins))


# The root.
root = Sheet("root", ROOT)
root.path = f"/{ROOT}"

def at_root(r):
    return [(f"/{ROOT}", r)]


root.symbol("Ryu_Test:R", "R1", "10k", (63.5, 50.8), paths=at_root("R1"))
root.symbol("Ryu_Test:R", "R2", "1k", (88.9, 50.8), angle=90, mirror="y", paths=at_root("R2"))
# R1.1 and R2.1: a wire with a corner, and SDA, a global label, on it.
a, b = root.pins[("R1", "1")], root.pins[("R2", "1")]
root.wire(a, (a[0], 40.64))
root.wire((a[0], 40.64), (b[0], 40.64))
root.wire((b[0], 40.64), b)
root.label("global_label", "SDA", (a[0], 40.64), "bidirectional")
# R1.2 on GND.
root.power("GND", root.pins[("R1", "2")], 1)
# Chan, twice: A's IN to R2.2, B's IN to R3.1.
root.sheet("A", "chan.kicad_sch", (127, 38.1), (25.4, 12.7), [("IN", "input", (127, 44.45))], SHEET_A, "2")
root.sheet("B", "chan.kicad_sch", (127, 63.5), (25.4, 12.7), [("IN", "input", (127, 69.85))], SHEET_B, "3")
c = root.pins[("R2", "2")]
root.wire(c, (c[0], 44.45))
root.wire((c[0], 44.45), (127, 44.45))
# R3, not placed on the board, between B's IN and +3V3 (with a flag).
root.symbol("Ryu_Test:R", "R3", "0", (101.6, 76.2), angle=90, paths=at_root("R3"), dnp=True)
d, e = root.pins[("R3", "1")], root.pins[("R3", "2")]
root.wire(d, (d[0], 69.85))
root.wire((d[0], 69.85), (127, 69.85))
root.power("+3V3", e, 2)
root.power("PWR_FLAG", e, 3)
# U1: two units of one part, on the USB pair and D0; unit 2's output
# not connected; its hidden VCC joins VCC.
root.symbol("Ryu_Test:QUAD", "U1", "QUAD", (63.5, 101.6), unit=1, paths=at_root("U1"))
u1 = dict((k, v) for k, v in root.pins.items() if k[0] == "U1")
root.symbol("Ryu_Test:QUAD", "U1", "QUAD", (101.6, 101.6), unit=2, paths=at_root("U1"))
root.label("label", "USB_DP", u1[("U1", "1")])
root.label("label", "USB_DN", u1[("U1", "2")])
root.label("label", "D0", root.pins[("U1", "3")])
root.no_connect(root.pins[("U1", "4")])
for ref, x, lab in [("R6", 50.8, "USB_DP"), ("R7", 76.2, "USB_DN"), ("R4", 114.3, "D0"), ("R5", 127, "D1")]:
    root.symbol("Ryu_Test:R", ref, "22", (x, 127), paths=at_root(ref))
    root.label("label", lab, root.pins[(ref, "1")])
    root.power("GND", root.pins[(ref, "2")], 10 + int(ref[1:]))
# A bus of D0 and D1, its label on it.
root.bus((114.3, 116.84), (127, 116.84))
root.label("label", "D[0..1]", (114.3, 116.84))
# Power: P's VOUT to R12.1; R12.2 on GND.
root.sheet("Power", "power.kicad_sch", (152.4, 88.9), (25.4, 12.7), [("VOUT", "output", (152.4, 95.25))], SHEET_P, "4")
root.symbol("Ryu_Test:R", "R12", "100k", (139.7, 101.6), paths=at_root("R12"))
f_ = root.pins[("R12", "1")]
root.wire(f_, (f_[0], 95.25))
root.wire((f_[0], 95.25), (152.4, 95.25))
root.power("GND", root.pins[("R12", "2")], 4)

# Chan: R10 between SDA (global) and IN; R11 under B.
chan = Sheet("chan", uid("chan"))
chan.path = None
paths_a, paths_b = f"/{ROOT}/{SHEET_A}", f"/{ROOT}/{SHEET_B}"
chan.symbol("Ryu_Test:R", "R10", "47k", (76.2, 63.5), paths=[(paths_a, "R10"), (paths_b, "R11")])
chan.label("global_label", "SDA", chan.pins[("R10", "1")], "bidirectional")
chan.label("hierarchical_label", "IN", chan.pins[("R10", "2")], "input")

# Power: R8 between VOUT and +3V3, R9 between VOUT and GND.
pw = Sheet("power", uid("power"))
pw.path = f"/{ROOT}/{SHEET_P}"
pw.symbol("Ryu_Test:R", "R8", "10k", (76.2, 63.5), paths=[(pw.path, "R8")])
pw.symbol("Ryu_Test:R", "R9", "10k", (76.2, 76.2), paths=[(pw.path, "R9")])
pw.power("+3V3", pw.pins[("R8", "1")], 5)
g, h = pw.pins[("R8", "2")], pw.pins[("R9", "1")]
pw.wire(g, h)
pw.label("hierarchical_label", "VOUT", (g[0], (g[1] + h[1]) / 2), "output")
pw.power("GND", pw.pins[("R9", "2")], 6)

# What it is drawn to be.
net("R1.1", "R2.1", "R10.1", "R11.1")
net("R1.2", "R4.2", "R5.2", "R6.2", "R7.2", "R9.2", "R12.2")
net("R2.2", "R10.2")
net("R3.1", "R11.2")
net("R3.2", "R8.1")
net("U1.1", "R6.1")
net("U1.2", "R7.1")
net("U1.3", "R4.1")
net("R8.2", "R9.1", "R12.1")

libs_root = [R_SYM, QUAD_SYM, power_sym("GND"), power_sym("+3V3"), power_sym("PWR_FLAG", "power_out", False)]
open("ryu_demo.kicad_sch", "w").write(root.text(libs_root, root=True))
open("chan.kicad_sch", "w").write(chan.text([R_SYM]))
open("power.kicad_sch", "w").write(pw.text([R_SYM, power_sym("GND"), power_sym("+3V3")]))
open("ryu_demo.nets", "w").write("".join(" ".join(n) + "\n" for n in sorted(nets)))

PRO = """{
  "board": {
    "design_settings": {
      "rules": {
        "min_clearance": 0.15,
        "min_track_width": 0.15,
        "min_via_diameter": 0.4,
        "min_through_hole_diameter": 0.2,
        "min_hole_to_hole": 0.25,
        "min_copper_edge_clearance": 0.3,
        "min_via_annular_width": 0.1,
        "min_hole_clearance": 0.25
      }
    }
  },
  "meta": {"filename": "ryu_demo.kicad_pro", "version": 3},
  "net_settings": {
    "classes": [
      {"name": "Default", "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.6, "via_drill": 0.3, "diff_pair_width": 0.2, "diff_pair_gap": 0.25},
      {"name": "USB", "clearance": 0.2, "track_width": 0.3, "via_diameter": 0.6, "via_drill": 0.3, "diff_pair_width": 0.2, "diff_pair_gap": 0.15}
    ],
    "meta": {"version": 4},
    "netclass_assignments": null,
    "netclass_patterns": [{"netclass": "USB", "pattern": "USB_D*"}]
  },
  "sheets": [["%s", "Root"], ["%s", "A"], ["%s", "B"], ["%s", "Power"]]
}
""" % (ROOT, SHEET_A, SHEET_B, SHEET_P)
open("ryu_demo.kicad_pro", "w").write(PRO)

# The board: four copper layers, the parts placed (three on the bottom,
# some turned), SDA routed with an arc, vias through and blind, a GND
# plane on In1, a rule area, a mounting hole, a test point with no
# symbol, a rounded outline with a round cutout.
R0402 = [("1", (-0.51, 0)), ("2", (0.51, 0))]
SOIC5 = [("1", (-2.7, -1.27)), ("2", (-2.7, 1.27)), ("3", (2.7, 1.27)), ("4", (2.7, -1.27)), ("5", (0, -2.54))]
NETS = ["", "GND", "SDA", "N2", "N3", "+3V3", "USB_DP", "USB_DN", "D0", "D1", "VOUT", "VCC"]
PAD_NET = {
    ("R1", "1"): "SDA", ("R1", "2"): "GND", ("R2", "1"): "SDA", ("R2", "2"): "N2",
    ("R3", "1"): "N3", ("R3", "2"): "+3V3", ("R4", "1"): "D0", ("R4", "2"): "GND",
    ("R5", "1"): "D1", ("R5", "2"): "GND", ("R6", "1"): "USB_DP", ("R6", "2"): "GND",
    ("R7", "1"): "USB_DN", ("R7", "2"): "GND", ("R8", "1"): "+3V3", ("R8", "2"): "VOUT",
    ("R9", "1"): "VOUT", ("R9", "2"): "GND", ("R10", "1"): "SDA", ("R10", "2"): "N2",
    ("R11", "1"): "SDA", ("R11", "2"): "N3", ("R12", "1"): "VOUT", ("R12", "2"): "GND",
    ("U1", "1"): "USB_DP", ("U1", "2"): "USB_DN", ("U1", "3"): "D0", ("U1", "5"): "VCC",
    ("TP1", "1"): "GND",
}


def net_of(ref, pin):
    n = PAD_NET.get((ref, pin), "")
    return f'(net {NETS.index(n)} "{n}")'


def footprint(lib, ref, value, at, angle, bottom, path, pads, size=(0.54, 0.64), shape="roundrect"):
    s = "B" if bottom else "F"
    sy = -1 if bottom else 1
    path_s = f'\t\t(path "{path}")\n' if path else ""
    out = (f'\t(footprint "{lib}" (layer "{s}.Cu") (uuid "{uid("fp:" + ref)}") (at {fmt(at[0])} {fmt(at[1])} {angle})\n'
           f'\t\t(property "Reference" "{ref}" (at 0 {fmt(-1.17 * sy)} {angle}) (layer "{s}.SilkS") (uuid "{uid("fpr:" + ref)}") (effects (font (size 1 1) (thickness 0.15)){" (justify mirror)" if bottom else ""}))\n'
           f'\t\t(property "Value" "{value}" (at 0 {fmt(1.17 * sy)} {angle}) (layer "{s}.Fab") (uuid "{uid("fpv:" + ref)}") (effects (font (size 1 1) (thickness 0.15)){" (justify mirror)" if bottom else ""}))\n'
           f'{path_s}\t\t(attr smd)\n'
           f'\t\t(fp_line (start -0.15 {fmt(-0.38 * sy)}) (end 0.15 {fmt(-0.38 * sy)}) (stroke (width 0.12) (type solid)) (layer "{s}.SilkS") (uuid "{uid("fpl:" + ref)}"))\n'
           f'\t\t(fp_rect (start -0.93 {fmt(-0.47 * sy)}) (end 0.93 {fmt(0.47 * sy)}) (stroke (width 0.05) (type solid)) (fill no) (layer "{s}.CrtYd") (uuid "{uid("fpc:" + ref)}"))\n')
    if lib.endswith("SOIC-5"):
        out = out.replace("(start -0.93", "(start -3.8").replace("(end 0.93", "(end 3.8").replace(f"{fmt(-0.47 * sy)}) (end", f"{fmt(-3.5 * sy)}) (end").replace(f"{fmt(0.47 * sy)}) (stroke (width 0.05)", f"{fmt(2.2 * sy)}) (stroke (width 0.05)")
    for num, (x, y) in pads:
        extra = " (roundrect_rratio 0.25)" if shape == "roundrect" else ""
        out += (f'\t\t(pad "{num}" smd {shape} (at {fmt(x)} {fmt(y * sy)} {angle}) (size {fmt(size[0])} {fmt(size[1])}) '
                f'(layers "{s}.Cu" "{s}.Mask" "{s}.Paste"){extra} {net_of(ref, num)} (uuid "{uid("pad:" + ref + num)}"))\n')
    return out + "\t)\n"


fps = []
# Root parts: by their symbol's UUID (`/<uuid>`), chan's by its sheet's.
place = {
    "R1": ((126, 118), 180, False), "R2": ((133, 118), 180, False), "R3": ((133, 110), 0, False),
    "R4": ((137, 129.27), 0, True), "R5": ((137, 133), 0, True), "R6": ((123, 126.73), 180, True),
    "R7": ((123, 129.27), 180, False), "R12": ((137.5, 114), 0, False),
}
values = {"R1": "10k", "R2": "1k", "R3": "0", "R4": "22", "R5": "22", "R6": "22", "R7": "22", "R12": "100k"}
for ref, (at, angle, bottom) in place.items():
    fps.append(footprint("Ryu_Test:R_0402", ref, values[ref], at, angle, bottom, f"/{uid('root:' + ref + ':1')}", R0402))
fps.append(footprint("Ryu_Test:R_0402", "R8", "10k", (136, 110), 0, False, f"/{SHEET_P}/{uid('power:R8:1')}", R0402))
fps.append(footprint("Ryu_Test:R_0402", "R9", "10k", (139, 110), 0, False, f"/{SHEET_P}/{uid('power:R9:1')}", R0402))
fps.append(footprint("Ryu_Test:R_0402", "R10", "47k", (130, 118), 0, False, f"/{SHEET_A}/{uid('chan:R10:1')}", R0402))
fps.append(footprint("Ryu_Test:R_0402", "R11", "47k", (130, 110), 0, False, f"/{SHEET_B}/{uid('chan:R10:1')}", R0402))
fps.append(footprint("Ryu_Test:SOIC-5", "U1", "QUAD", (130, 128), 0, False, f"/{uid('root:U1:1')}", SOIC5, (1.5, 0.6), "rect"))
# A test point with no symbol.
fps.append(footprint("Ryu_Test:TP", "TP1", "TP", (150, 133), 0, False, None, [("1", (0, 0))], (1.0, 1.0), "circle"))
# A mounting hole: the board's, no part.
fps.append(f'\t(footprint "Ryu_Test:MountingHole" (layer "F.Cu") (uuid "{uid("fp:H1")}") (at 104 136)\n'
           f'\t\t(property "Reference" "H1" (at 0 -3 0) (layer "F.SilkS") (uuid "{uid("fpr:H1")}") (effects (font (size 1 1) (thickness 0.15))))\n'
           f'\t\t(property "Value" "M3" (at 0 3 0) (layer "F.Fab") (uuid "{uid("fpv:H1")}") (effects (font (size 1 1) (thickness 0.15))))\n'
           f'\t\t(attr exclude_from_pos_files exclude_from_bom board_only)\n'
           f'\t\t(pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask") (uuid "{uid("pad:H1")}"))\n\t)\n')

def seg(a, b, layer, net, n):
    w = "0.3" if net.startswith("USB") else "0.25"
    return (f'\t(segment (start {fmt(a[0])} {fmt(a[1])}) (end {fmt(b[0])} {fmt(b[1])}) (width {w}) '
            f'(layer "{layer}") (net {NETS.index(net)}) (uuid "{uid("seg:" + str(n))}"))\n')

items = []
n = [0]


def track(net, *pts, layer="F.Cu"):
    for a, b in zip(pts, pts[1:]):
        n[0] += 1
        items.append(seg(a, b, layer, net, n[0]))


def via(net, at, layers=("F.Cu", "B.Cu"), kind=""):
    n[0] += 1
    k = f" {kind}" if kind else ""
    items.append(f'\t(via{k} (at {fmt(at[0])} {fmt(at[1])}) (size 0.6) (drill 0.3) (layers "{layers[0]}" "{layers[1]}") (net {NETS.index(net)}) (uuid "{uid("via:" + str(n[0]))}"))\n')


# Row 1: R11 | R3 | R8 | R9 in series (N3, +3V3, VOUT), R12 below on
# VOUT through a blind via's corner.
track("N3", (130.51, 110), (132.49, 110))
track("+3V3", (133.51, 110), (135.49, 110))
track("VOUT", (136.51, 110), (138.49, 110))
track("VOUT", (137.5, 110), (137.5, 112.5), (136.99, 112.5), (136.99, 114))
via("VOUT", (137.5, 112.5), ("F.Cu", "In2.Cu"), "blind")
# Row 2: R1 | R10 | R2 (N2 between R10 and R2).
track("N2", (130.51, 118), (132.49, 118))
# SDA: R11.1, R10.1, R1.1 and, round below with an arc, R2.1.
track("SDA", (129.49, 110), (129.49, 118))
track("SDA", (126.51, 118), (129.49, 118))
track("SDA", (133.51, 118), (133.51, 119.5))
items.append(f'\t(arc (start 133.51 119.5) (mid 133.217107 120.207107) (end 132.51 120.5) (width 0.25) (layer "F.Cu") (net {NETS.index("SDA")}) (uuid "{uid("arc:1")}"))\n')
track("SDA", (132.51, 120.5), (129.49, 120.5), (129.49, 118))
# The USB pair: DN on top to R7, DP down a via to R6 on the bottom.
track("USB_DN", (123.51, 129.27), (127.3, 129.27))
track("USB_DP", (127.3, 126.73), (125, 126.73))
via("USB_DP", (125, 126.73))
track("USB_DP", (125, 126.73), (123.51, 126.73), layer="B.Cu")
# D0: U1.3 down a via to R4 on the bottom.
track("D0", (132.7, 129.27), (135, 129.27))
via("D0", (135, 129.27))
track("D0", (135, 129.27), (136.49, 129.27), layer="B.Cu")
# GND: each pad a via to the In1 plane.
for pad, v, layer in [
    ((139.51, 110), (141, 110), "F.Cu"), ((138.01, 114), (139.5, 114), "F.Cu"),
    ((125.49, 118), (124, 118), "F.Cu"), ((122.49, 129.27), (121, 129.27), "F.Cu"),
    ((122.49, 126.73), (121, 126.73), "B.Cu"), ((137.51, 129.27), (139, 129.27), "B.Cu"),
    ((137.51, 133), (139, 133), "B.Cu"), ((150, 133), (150, 131), "F.Cu"),
]:
    track("GND", pad, v, layer=layer)
    via("GND", v)
items.append(f'\t(zone (net {NETS.index("GND")}) (net_name "GND") (layer "In1.Cu") (uuid "{uid("zone:gnd")}") (hatch edge 0.5) (priority 1)\n'
             f'\t\t(connect_pads (clearance 0.3)) (min_thickness 0.25) (filled_areas_thickness no)\n'
             f'\t\t(fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5) (island_removal_mode 1))\n'
             f'\t\t(polygon (pts (xy 102 102) (xy 158 102) (xy 158 138) (xy 102 138))))\n')
items.append(f'\t(zone (net 0) (net_name "") (layer "B.Cu") (uuid "{uid("zone:keep")}") (name "nothing here") (hatch edge 0.5)\n'
             f'\t\t(connect_pads (clearance 0)) (min_thickness 0.25)\n'
             f'\t\t(keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))\n'
             f'\t\t(fill (thermal_gap 0.5) (thermal_bridge_width 0.5))\n'
             f'\t\t(polygon (pts (xy 142 128) (xy 148 128) (xy 148 134) (xy 142 134))))\n')
# The outline: a 60 × 40 mm board with one rounded corner, a round
# cutout.
edge = [((100, 100), (160, 100)), ((160, 100), (160, 135)), ((155, 140), (100, 140)), ((100, 140), (100, 100))]
for i, (a, b) in enumerate(edge):
    items.append(f'\t(gr_line (start {a[0]} {a[1]}) (end {b[0]} {b[1]}) (stroke (width 0.05) (type default)) (layer "Edge.Cuts") (uuid "{uid("edge:" + str(i))}"))\n')
items.append(f'\t(gr_arc (start 160 135) (mid 158.535534 138.535534) (end 155 140) (stroke (width 0.05) (type default)) (layer "Edge.Cuts") (uuid "{uid("edge:arc")}"))\n')
items.append(f'\t(gr_circle (center 155 105) (end 157 105) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") (uuid "{uid("edge:hole")}"))\n')
items.append(f'\t(gr_text "RYU DEMO" (at 130 137 0) (layer "F.SilkS") (uuid "{uid("text:1")}") (effects (font (size 1 1) (thickness 0.15))))\n')

STACK = """	(setup
		(stackup
			(layer "F.SilkS" (type "Top Silk Screen"))
			(layer "F.Paste" (type "Top Solder Paste"))
			(layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
			(layer "F.Cu" (type "copper") (thickness 0.035))
			(layer "dielectric 1" (type "prepreg") (thickness 0.2104) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
			(layer "In1.Cu" (type "copper") (thickness 0.0152))
			(layer "dielectric 2" (type "core") (thickness 1.065) (material "FR4") (epsilon_r 4.6) (loss_tangent 0.02))
			(layer "In2.Cu" (type "copper") (thickness 0.0152))
			(layer "dielectric 3" (type "prepreg") (thickness 0.2104) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
			(layer "B.Cu" (type "copper") (thickness 0.035))
			(layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01))
			(layer "B.Paste" (type "Bottom Solder Paste"))
			(layer "B.SilkS" (type "Bottom Silk Screen"))
			(copper_finish "None")
			(dielectric_constraints no))
		(pad_to_mask_clearance 0)
		(allow_soldermask_bridges_in_footprints no))
"""
LAYERS = """	(layers
		(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)
		(9 "F.Adhes" user "F.Adhesive") (11 "B.Adhes" user "B.Adhesive")
		(13 "F.Paste" user) (15 "B.Paste" user) (5 "F.SilkS" user "F.Silkscreen") (7 "B.SilkS" user "B.Silkscreen")
		(1 "F.Mask" user) (3 "B.Mask" user) (17 "Dwgs.User" user "User.Drawings") (19 "Cmts.User" user "User.Comments")
		(25 "Edge.Cuts" user) (27 "Margin" user) (31 "F.CrtYd" user "F.Courtyard") (29 "B.CrtYd" user "B.Courtyard")
		(35 "F.Fab" user) (33 "B.Fab" user))
"""
nets_s = "".join(f'\t(net {i} "{n}")\n' for i, n in enumerate(NETS))
open("ryu_demo.kicad_pcb", "w").write(
    "(kicad_pcb\n\t(version 20241229)\n\t(generator \"ryueda_tests\")\n\t(generator_version \"9.0\")\n"
    "\t(general (thickness 1.6) (legacy_teardrops no))\n\t(paper \"A4\")\n" + LAYERS + STACK + nets_s
    + "".join(fps) + "".join(items) + "\t(embedded_fonts no)\n)\n")
open("ryu_demo.kicad_dru", "w").write(
    "(version 1)\n"
    "(rule \"tracks\" (constraint track_width (min 0.15mm)))\n"
    "(rule \"usb\" (condition \"A.NetClass == 'USB'\") (constraint clearance (min 0.2mm)))\n"
    "(rule \"inner\" (layer inner) (constraint clearance (min 0.3mm)))\n")
