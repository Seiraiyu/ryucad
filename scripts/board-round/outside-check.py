#!/usr/bin/env python3
"""Looks a routed board over from outside ryueda (ryueda 16.K, #1577).

    ryueda board scene <board> > scene.json
    python3 -I scripts/board-round/outside-check.py scene.json

It reads the scene's shapes alone, never its findings, and shares no code
or rule with `board drc`, so a round can hold one against the other. It
says, one line each:

    via-pad          a via's copper on, or within 0.25 mm of, a surface pad
                     of its net
    text-pad         a designator's strokes on a pad
    text-via         a designator's strokes on a via
    text-mark        a designator's strokes on its own part's silk, such as
                     a pin 1 bar
    text-angle       a designator upside down, or reading down the board
    between-pins     a track among a surface part's pads, of a net that
                     isn't the part's
    over-split       a signal on an outer layer over two nets' copper on the
                     layer next to it
    open-end         a track's end that touches nothing of its net
    corner-entry     a track leaving a surface pad slantwise at its corner

It exits 1 when it says anything, 2 when the scene can't be read.
"""

import json
import math
import re
import sys

NEAR = 250_000
# The scene draws a round as a polygon whose corners may stand outside the true
# circle by a fraction of a micrometre, so a via at exactly `NEAR` isn't said.
FACET = 1_000


# --- shapes: a polygon is a list of rings of [x, y] in nanometres ---------

def edges(poly):
    for ring in poly:
        for i, a in enumerate(ring):
            yield ring[i - 1], a


def inside(p, poly):
    odd = False
    for (ax, ay), (bx, by) in edges(poly):
        if (ay > p[1]) != (by > p[1]) and p[0] < (bx - ax) * (p[1] - ay) / (by - ay) + ax:
            odd = not odd
    return odd


def to_segment(p, a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    n = dx * dx + dy * dy
    t = 0 if n == 0 else max(0, min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / n))
    return math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy)


def cross(a, b, c):
    return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])


def box(poly):
    xs, ys = [p[0] for p in poly[0]], [p[1] for p in poly[0]]
    return min(xs), min(ys), max(xs), max(ys)


def apart(p, q, most):
    """The distance between two polygons, or `most` when it is past that."""
    a, b = box(p), box(q)
    if max(b[0] - a[2], a[0] - b[2], b[1] - a[3], a[1] - b[3]) >= most:
        return most
    if inside(p[0][0], q) or inside(q[0][0], p):
        return 0
    best = most
    for a, b in edges(p):
        for c, d in edges(q):
            if (cross(a, b, c) > 0) != (cross(a, b, d) > 0) and \
                    (cross(c, d, a) > 0) != (cross(c, d, b) > 0):
                return 0
            best = min(best, to_segment(a, c, d), to_segment(c, a, b))
    return best


def near(p, polys, most):
    """Whether point `p` is within `most` of any of `polys`."""
    return any(inside(p, q) or any(to_segment(p, a, b) <= most for a, b in edges(q))
               for q in polys)


def ring_area(ring):
    return sum(ring[i - 1][0] * a[1] - a[0] * ring[i - 1][1] for i, a in enumerate(ring)) / 2


def area(poly):
    return abs(ring_area(poly[0])) - sum(abs(ring_area(r)) for r in poly[1:])


def length(poly):
    return sum(math.dist(a, b) for a, b in edges(poly))


def centroid(poly):
    x = y = n = 0
    for i, ring in enumerate(poly):
        sign = 1 if (ring_area(ring) > 0) == (i == 0) else -1
        for (ax, ay), (bx, by) in edges([ring]):
            c = (ax * by - bx * ay) * sign
            x, y, n = x + (ax + bx) * c, y + (ay + by) * c, n + 3 * c
    return x / n, y / n


def hull(points):
    points = sorted(map(tuple, points))
    out = []
    for seq in (points, points[::-1]):
        part = []
        for p in seq:
            while len(part) > 1 and cross(part[-2], part[-1], p) <= 0:
                part.pop()
            part.append(p)
        out += part[:-1]
    return [out]


def width(poly):
    """A track's width, from its area and the length of its outline."""
    p, a = length(poly), area(poly)
    return (p / 2 - math.sqrt(max(0, p * p / 4 - math.pi * a))) / (math.pi / 2)


def ends(poly):
    """A track's round ends: where its outline turns right about within half
    a circle of its width. Each is a centre and the way it points."""
    w = width(poly)
    ring = [p for i, p in enumerate(poly[0]) if p != poly[0][i - 1]]
    if ring_area(ring) < 0:
        ring.reverse()
    n, found = len(ring), []
    way = [math.atan2(ring[(i + 1) % n][1] - ring[i][1], ring[(i + 1) % n][0] - ring[i][0])
           for i in range(n)]
    for i in range(n):
        turn = run = 0
        j = i
        while run <= math.pi * w / 2 * 1.05 and j < i + n:
            j += 1
            step = (way[j % n] - way[(j - 1) % n] + math.pi) % (2 * math.pi) - math.pi
            if step < -1e-3:
                break
            turn += step
            if turn > math.radians(172):
                a, b = ring[(i + 1) % n], ring[j % n]
                found.append((((a[0] + b[0]) / 2, (a[1] + b[1]) / 2),
                              math.atan2(a[0] - b[0], b[1] - a[1])))
                break
            run += math.dist(ring[j % n], ring[(j + 1) % n])
    # One per end: starts next to each other name the same one.
    out = []
    for at, d in found:
        if all(math.dist(at, o[0]) > w * 0.6 for o in out):
            out.append((at, d))
    return out, w


# --- the board -------------------------------------------------------------

# Which way a letter's weight lies from the middle of its box when it reads
# left to right, in degrees: C is heavy on the left, U below, J on the right
# and R above, as the stroke font draws them.
HEAVY = {"C": 180, "R": 117, "U": 270, "J": 346}


class Board:
    def __init__(self, scene):
        self.copper = scene["copper"]
        self.of = {}
        for o in scene["owners"]:
            o["name"] = o["ref"].split(":", 1)[1]
            self.of.setdefault(o["kind"], []).append(o)
        for kind in ("via", "pad", "track", "part", "pour"):
            self.of.setdefault(kind, [])
        self.surface = [(p, at[0]) for p in self.of["pad"]
                        if len(at := [c for c in self.copper if c in p["layers"]]) == 1]
        self.said = []

    def say(self, kind, *names):
        if (kind, *names) not in self.said:
            self.said.append((kind, *names))

    def vias(self):
        for pad, layer in self.surface:
            for via in self.of["via"]:
                if via["net"] == pad["net"] and layer in via["layers"] and min(
                        apart(a, b, NEAR) for a in via["layers"][layer]
                        for b in pad["layers"][layer]) < NEAR - FACET:
                    self.say("via-pad", via["name"], pad["name"])

    def designators(self):
        """Each part's designator: its strokes, a side's silk less the bars."""
        out = []
        for part in self.of["part"]:
            for side in ("top", "bottom"):
                glyphs = []
                for poly in part["layers"].get("silk." + side, []):
                    x0, y0, x1, y1 = box(poly)
                    if area(poly) < 0.85 * (x1 - x0) * (y1 - y0):
                        glyphs.append(poly)
                if glyphs:
                    out.append((part["name"], side, glyphs))
        return out

    def texts(self):
        texts = self.designators()
        for name, side, glyphs in texts:
            for pad in self.of["pad"]:
                if any(apart(g, p, 1) == 0 for g in glyphs
                       for p in pad["layers"].get("copper." + side, [])):
                    self.say("text-pad", name, pad["name"])
            for via in self.of["via"]:
                if any(apart(g, v, 1) == 0 for g in glyphs
                       for v in via["layers"].get("copper." + side, [])):
                    self.say("text-via", name, via["name"])
            # A letter's strokes are one polygon, so what of its own part's
            # silk it touches is the footprint's art.
            own = next(p for p in self.of["part"] if p["name"] == name)
            if any(g is not q and apart(g, q, 1) == 0 for g in glyphs
                   for q in own["layers"]["silk." + side]):
                self.say("text-mark", name)
        # A letter is the shape every designator starting with it holds.
        shape = lambda g: area(g) / length(g) ** 2
        for name, side, glyphs in texts:
            letter = re.match("[A-Z]+", name).group()
            alike = [g for n, _, g in texts if n[0] == letter and n != name]
            if letter not in HEAVY or not alike:
                continue
            first = min(glyphs, key=lambda g: max(
                min(abs(shape(g) / shape(o) - 1) for o in other) for other in alike))
            x0, y0, x1, y1 = box(first)
            x, y = centroid(first)
            way = math.degrees(math.atan2(y - (y0 + y1) / 2, x - (x0 + x1) / 2))
            if side == "bottom":
                way = 180 - way
            turned = round((way - HEAVY[letter]) / 90) % 4
            if turned in (2, 3):
                self.say("text-angle", name)

    def pins(self):
        parts = {}
        for pad, layer in self.surface:
            parts.setdefault((pad["name"].rsplit("/", 1)[0], layer), []).append(pad)
        for (name, layer), pads in parts.items():
            around = hull([p for pad in pads for poly in pad["layers"][layer] for p in poly[0]])
            for track in self.of["track"]:
                if track["net"] not in {p["net"] for p in pads} and any(
                        apart(t, around, 1) == 0 for t in track["layers"].get(layer, [])):
                    self.say("between-pins", track["name"], name)

    def split(self):
        for outer, plane in ((0, 1), (-1, -2)):
            under = [(p["net"], poly) for p in self.of["pour"]
                     for poly in p["layers"].get(self.copper[plane], [])]
            for track in self.of["track"]:
                if track["net"].startswith("rail:"):
                    continue
                nets = {net for poly in track["layers"].get(self.copper[outer], [])
                        for net, q in under if apart(poly, q, 1) == 0}
                if len(nets) > 1:
                    self.say("over-split", track["name"])

    def tracks(self):
        for track in self.of["track"]:
            for layer, polys in track["layers"].items():
                rest = [poly for kind in ("via", "pad", "track", "pour") for o in self.of[kind]
                        if o is not track and o["net"] == track["net"]
                        for poly in o["layers"].get(layer, [])]
                for at, way in (e for poly in polys for e in ends(poly)[0]):
                    w = width(polys[0])
                    if not near(at, rest, w / 2):
                        self.say("open-end", track["name"])
                    for pad, side in self.surface:
                        if side == layer and pad["net"] == track["net"] \
                                and near(at, pad["layers"][layer], 0):
                            self.entry(track, w, at, way, pad, pad["layers"][layer][0])

    def entry(self, track, w, at, way, pad, shape):
        b = box(shape)
        # A round pad has no corner.
        if area(shape) < 0.85 * (b[2] - b[0]) * (b[3] - b[1]):
            return
        slant = math.degrees(way) % 90
        if min(slant, 90 - slant) < 10:
            return
        # Back along the track from its end, to where it leaves the pad.
        dx, dy = -math.cos(way), -math.sin(way)
        out = min(((b[2] if dx > 0 else b[0]) - at[0]) / dx,
                  ((b[3] if dy > 0 else b[1]) - at[1]) / dy)
        x, y = at[0] + dx * out, at[1] + dy * out
        if min(math.hypot(x - cx, y - cy) for cx in (b[0], b[2]) for cy in (b[1], b[3])) < w:
            self.say("corner-entry", track["name"], pad["name"])

    def check(self):
        self.vias()
        self.texts()
        self.pins()
        self.split()
        self.tracks()
        return self.said


def main(args):
    try:
        with open(args[0]) if args else sys.stdin as f:
            scene = json.load(f)
        said = Board(scene.get("result", scene)).check()
    except (OSError, ValueError, KeyError) as e:
        print(f"outside-check: {e!r}", file=sys.stderr)
        return 2
    for line in said:
        print(*line)
    return 1 if said else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
