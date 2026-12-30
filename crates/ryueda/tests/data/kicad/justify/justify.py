#!/usr/bin/env python3
"""The justified-text probe (#2398): what kicad-cli draws, measured.

    python3 justify.py board OUT      writes OUT/justify.kicad_pcb and its
                                      twin, OUT/plain.kicad_pcb
    kicad-cli pcb export gerbers --layers F.SilkS,B.SilkS --precision 6 \\
        -o OUT/justify/ OUT/justify.kicad_pcb        (and plain, likewise)
    python3 justify.py measure OUT    writes OUT/justify.txt

Written from KiCad's published file format; every number in justify.txt is
fitted to the strokes of the Gerbers kicad-cli wrote, never computed from a
rule. The twin holds each text centred, unturned and unmirrored. KiCad draws
a string's strokes in the same order each time, so a text's points match its
twin's one to one, and the fit gives the turn, the mirror and the offset.
"""
import cmath, itertools, math, re, sys

PITCH, ACROSS = 14, 24
AT = (0.7, 0.4)
JUST = list(itertools.product(["left", "", "right"], ["top", "", "bottom"]))
CORNERS = [("left", "bottom"), ("right", "top"), ("left", "top"), ("right", "bottom")]


def cells():
    out = []

    def add(kind, just, turn, side="F", part=0, mirror=None, upright=True, size=(1, 1), line=0.15):
        n = len(out)
        out.append(dict(kind=kind, h=just[0], v=just[1], turn=turn, side=side, part=part,
                        mirror=side == "B" if mirror is None else mirror,
                        upright=upright, size=size, line=line, ref=f"C{n + 100}",
                        at=(20 + PITCH * (n % ACROSS), 20 + PITCH * (n // ACROSS))))

    for n, (kind, just, turn, side) in enumerate(itertools.product(
            ["reference", "value", "user"], JUST, [0, 90, 180, 270, 37, 143], "FB")):
        add(kind, just, turn, side, part=[0, 90, 180, 217][(n // 2 + n // 12) % 4])
    for just, turn, side in itertools.product(JUST, [0, 90, 180, 37], "FB"):
        add("board", just, turn, side)
    for kind, just, turn, side in itertools.product(["reference", "user"], CORNERS, [180, 270, 143], "FB"):
        add(kind, just, turn, side, part=90, upright=False)
    for just, turn, side in itertools.product(CORNERS, [0, 180], "FB"):
        add("user", just, turn, side, mirror=side == "F")
    for kind, just, (size, line) in itertools.product(["reference", "board"], CORNERS[:2], [
            ((1.5, 1), 0.15), ((1, 1.5), 0.15), ((1, 1), 0.05), ((1, 1), 0.4), ((0.6, 0.8), 0.3), ((0.8, 0.6), 0.1)]):
        add(kind, just, 0, size=size, line=line)
    for just, turn, part in itertools.product(CORNERS, [0, 180], [0, 180]):
        add("variable", just, turn, part=part)
    return out


def board(plain):
    c = cells()
    w, h = PITCH * ACROSS + 26, PITCH * (len(c) // ACROSS + 1) + 26
    out = ['(kicad_pcb (version 20241229) (generator "ryueda_probe") (general (thickness 1.6)) (paper "A2")',
           '(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (25 "Edge.Cuts" user) (35 "F.Fab" user) (33 "B.Fab" user))',
           '(setup) (net 0 "")',
           f'(gr_rect (start 0 0) (end {w} {h}) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-4000-8000-ffffffffffff"))']
    for n, k in enumerate(c):
        uid = lambda i: f"00000000-0000-4000-8000-{n:08x}{i:04x}"
        words = [] if plain else [x for x in (k["h"], k["v"], "mirror" if k["mirror"] else "") if x]
        just = f" (justify {' '.join(words)})" if words else ""
        lock = "" if k["upright"] and not plain else " (unlocked yes)"
        turn = 0 if plain else k["turn"]
        layer = k["side"] + ".SilkS"
        font = f"(effects (font (size {k['size'][1]} {k['size'][0]}) (thickness {k['line']})){just})"
        x, y = k["at"]
        if k["kind"] == "board":
            out.append(f'(gr_text "{k["ref"]}" (at {x} {y} {turn}) (layer "{layer}") (uuid "{uid(1)}") {font})')
            continue
        text = lambda i: f'(at {AT[0]} {AT[1]} {turn}){lock} (layer "{layer}") (uuid "{uid(i)}") {font}'
        hid = lambda i: f'(at 0 0 {k["part"]}) (layer "{k["side"]}.Fab") (hide yes) (uuid "{uid(i)}") (effects (font (size 1 1) (thickness 0.15)))'
        ref = f'(property "Reference" "{k["ref"]}" {text(1) if k["kind"] == "reference" else hid(1)})'
        val = f'(property "Value" "{k["ref"]}" {text(2) if k["kind"] == "value" else hid(2)})'
        s = {"user": k["ref"], "variable": "${REFERENCE}"}.get(k["kind"])
        user = f' (fp_text user "{s}" {text(3)})' if s else ""
        pad = f' (pad "1" smd rect (at 0 0 {k["part"]}) (size 0.2 0.2) (layers "{k["side"]}.Cu") (uuid "{uid(4)}"))'
        out.append(f'(footprint "probe:{k["kind"]}" (layer "{k["side"]}.Cu") (uuid "{uid(0)}") (at {x} {y} {k["part"]}) {ref} {val}{user}{pad})')
    return "\n".join(out + [")", ""])


def anchor(k):
    x, y = k["at"]
    if k["kind"] != "board":
        a, (lx, ly) = math.radians(k["part"]), AT
        x, y = x + lx * math.cos(a) + ly * math.sin(a), y - lx * math.sin(a) + ly * math.cos(a)
    return complex(x, -y)


def strokes(folder, name, n):
    got = {}
    for side, ext in (("F", "gto"), ("B", "gbo")):
        pens, pen = {}, None
        for row in open(f"{folder}/{name}/{name}-{side}_Silkscreen.{ext}"):
            if m := re.match(r"%ADD(\d+)C,([\d.]+)", row):
                pens[m[1]] = float(m[2])
            elif m := re.match(r"D(\d+)\*", row):
                pen = pens[m[1]]
            elif m := re.match(r"X(-?\d+)Y(-?\d+)D0[12]\*", row):
                p = complex(int(m[1]) / 1e6, int(m[2]) / 1e6)
                i = round((p.real - 20) / PITCH) + ACROSS * round((-p.imag - 20) / PITCH)
                assert 0 <= i < n
                got.setdefault(i, (pen, []))[1].append(p)
    return got


def fit(a, b):
    """`b` as `a` mirrored left to right or not, turned, and moved."""
    ca, cb, best = sum(a) / len(a), sum(b) / len(b), None
    for m in (False, True):
        f = (lambda z: -z.conjugate()) if m else (lambda z: z)
        u = sum((w - cb) * f(z - ca).conjugate() for z, w in zip(a, b))
        u /= abs(u)
        miss = max(abs(w - cb - u * f(z - ca)) for z, w in zip(a, b))
        if best is None or miss < best[0]:
            best = (miss, m, u, cb - u * f(ca))
    return best


def measure(folder):
    c = cells()
    drawn, twin = strokes(folder, "justify", len(c)), strokes(folder, "plain", len(c))
    out = ["# What kicad-cli 9.0.8 draws of justify.kicad_pcb, fitted to its silk Gerbers by justify.py.",
           "# ref kind side part turn upright mirror justify width height line : drawn_turn drawn_mirror pen x y from to",
           "# x y: how far the text's centre stands from its place, along and up the text as drawn (mm).",
           "# from to: where its strokes' centre lines start and end along it, from its place (mm).", ""]
    for i, k in enumerate(c):
        (pen, b), (_, a) = drawn[i], twin[i]
        assert len(a) == len(b)
        miss, m, u, t = fit([z - anchor(k) for z in a], [z - anchor(k) for z in b])
        assert miss < 1e-5, (k, miss)
        turn = round(math.degrees(cmath.phase(u)) % 360, 1) % 360
        off = t / u
        ink = [((z - anchor(k)) / u).real for z in b]
        yes = lambda x: "yes" if x else "no"
        num = lambda x: f"{x:.5f}" if abs(x) > 2e-5 else "0.00000"
        out.append(f"{k['ref']} {k['kind']} {k['side']} {k['part']} {k['turn']} {yes(k['upright'])} {yes(k['mirror'])} "
                   f"{k['h'] or 'centre'},{k['v'] or 'centre'} {k['size'][0]} {k['size'][1]} {k['line']} : "
                   f"{turn:g} {yes(m)} {pen:g} {num(off.real)} {num(off.imag)} {num(min(ink))} {num(max(ink))}")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    what, folder = sys.argv[1:]
    if what == "board":
        for name, plain in (("justify", False), ("plain", True)):
            open(f"{folder}/{name}.kicad_pcb", "w").write(board(plain))
    else:
        open(f"{folder}/justify.txt", "w").write(measure(folder))
