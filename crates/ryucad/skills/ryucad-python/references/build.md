# Parts in build123d's idiom: ryucad.build

`ryucad.build` lets you write a part the way you would in build123d's
builder mode. It ships in the `ryucad` wheel, and `import ryucad` doesn't
load it. Each call inside `with BuildPart(...)` records one ryucad feature.
When the block ends, the whole part goes to ryucad as one `part.ensure` in
one `batch`: one change, one undo step, and the same files you would get by
writing the features by hand. Selectors become `query:` references, which
ryucad resolves on its side and writes as stable names.

```sh run=empty
ryucad init --unit mm
```

## The bake-off housing

```python run=empty
from ryucad.build import *

with BuildPart("housing", project=".", strict=True) as p:
    t = Param("t", 12)
    Box(100, 100, t, align=(Align.CENTER, Align.CENTER, Align.MIN))
    fillet(p.edges().filter_by(Axis.Z), radius=10)
    Cylinder(radius=30, height=t + 40, align=(Align.CENTER, Align.CENTER, Align.MIN))
    fillet(p.edges().filter_by(GeomType.CIRCLE).where(radius=30, z=t), radius=2)
    top = p.faces().sort_by(Axis.Z).last
    with Locations(top):
        CounterBoreHole(radius=15, counter_bore_radius=23.5, counter_bore_depth=14)

print(p.report)    # status, volume, bounds, check, warnings, failed features
assert p.report.volume == "181081.6214 mm^3", p.report
```

- **`Param("t", 12)` is a part parameter.** Arithmetic on it writes ryucad
  expressions (`t + 40` is `(t + 40 mm)`), so the part stays parametric.
  Using it as a Python value (`if t > 10`, `float(t)`) raises
  `ParamInPython`. To branch in Python, use `t.value`, the number you gave.
- **Run the script again** and nothing is written (`unchanged`). Change
  `Param("t", 15)` and only what depends on `t` is rewritten.
- **`fillet(edges, radius=)` and `chamfer(edges, length=)`** take any
  selection (`chamfer` also `length2=` or `angle=` with `reference=` a face).
- **`strict=True`** raises `BuildFailed` when a feature changes nothing,
  such as a hole that misses the part. Without it, the build raises only
  when a feature fails.

## Selectors

| build123d | ryucad query |
|---|---|
| `p.edges().filter_by(Axis.Z)` | `edge parallel=z` |
| `p.faces().filter_by(Axis.Z)` | `face normal=+z`, or `face normal=-z` |
| `.filter_by(GeomType.CIRCLE)` | `type=circle` |
| `.sort_by(Axis.Z).last` | `z=max one` |
| `p.edges(Select.LAST)` | `feature=<the last feature>` |
| `.where(radius=30, z=t)` | `radius=30mm z=t` (ryucad's own narrowing) |

- **`.last` means `z=max`:** the highest along the axis across the part's
  whole box, and exactly one match. When two faces tie, the build refuses
  rather than guessing. Narrow the selection first, for example
  `p.faces().filter_by(Axis.Z).where(normal="+z", z=t)`.
- **Some selections can't be written as a query:** `[2]`, `len()`,
  iteration, `group_by`, and `-`, `&`, `|` between selections. Each raises
  `NotExpressible` and suggests a query that can say it. `ryucad docs
  edges-and-faces` lists the terms.

## Sketches, extrude and revolve

```python run=empty
from ryucad.build import *

with BuildPart("manifold", project=".", strict=True) as p:
    w = Param("w", 80)
    Box(w, 50, 24, align=(Align.MIN, Align.MIN, Align.MIN))
    with BuildSketch(p.faces().sort_by(Axis.Z).last):
        RectangleRounded(40, 26, 4)
    extrude(amount=-8, mode=Mode.SUBTRACT)       # a pocket: into the face

with BuildPart("shaft", project=".", strict=True) as p:
    with BuildSketch(Plane.XZ):
        Polygon((0, 0), (10, 0), (10, 20), (5, 20), (5, 40), (0, 40), align=None)
    revolve(axis=Axis.Z)

print(p.report.volume)                           # 7853.981634 mm^3
```

- **Workplanes.** `BuildSketch` takes `Plane.XY` (the default),
  `Plane.XZ`, `Plane.YZ` and the others, `.offset(d)` and `.reverse()` of
  any of them, or one face. A sketch on a face has its origin at the face's
  centre, and its x runs along the part's x where it can.
- **Shapes.** `Rectangle`, `RectangleRounded`, `Circle`, `Polygon`, and
  `Polyline(..., close=True)`. Every size can be a `Param`. `Mode.SUBTRACT`
  draws an inner loop.
- **`extrude`** goes along the sketch's normal. On a face that is outward,
  so a pocket takes a negative `amount` (`-t` for a Param too; a sign
  inside a larger expression, such as `(t - 20)`, is written as it is). `both=True` goes `amount` each way.
- **`revolve`'s axis must lie in the sketch's plane.** The layer draws it in
  the sketch as a construction line, `axis`.

## Locations and holes

```python run=empty
from ryucad.build import *

with BuildPart("plate", project=".", strict=True) as p:
    Box(120, 120, 10)
    with GridLocations(10, 10, 10, 10):
        Hole(2)                                  # 100 holes: one sketch, one hole feature
    with PolarLocations(55, 6):
        Cylinder(4, 20, align=(Align.CENTER, Align.CENTER, Align.MIN))

assert p.report.failed == 0, p.report
```

- **`Locations`, `GridLocations`, `PolarLocations` and `Pos`** nest the
  way build123d's do. A primitive inside them becomes one feature per
  location (`cylinder1`, `cylinder1-2`, …). A hole is one sketch of points
  (`hole1-at`) and one `hole` feature.
- **Off the axes, `PolarLocations` points are ryucad expressions**, such as
  `(55 mm * cos(60 deg))`. ryucad evaluates them, never Python's math, so
  the files are the same on every machine.
- **A hole drills into a face.** Inside `Locations(face)` it drills at the
  face's centre, or at points you give within it. With no face, it drills
  from the top of the part (`z=max`) at the points' x and y.
- **The face's centre is the centre of its box.** That matches build123d's
  `Locations(face)` on rectangles, discs, rings and other symmetric faces.
  On an asymmetric face (an L, a D), give the points yourself.

## Hand edits and take_over

The layer keeps a record of each part it built in
`.ryucad-build/<part>.json`, which you commit. Before it writes, it checks
that nobody has changed the part since its last build:

```python run=empty
import ryucad
from ryucad.build import *

def plate(**kw):
    with BuildPart("bracket", project=".", **kw) as p:
        Box(60, 40, 6)
    return p

plate()
with ryucad.connect(".") as cad:     # someone adds a feature by hand
    cad.call("feature.add", part="bracket", type="cylinder", id="extra",
             params={"radius": "3 mm", "height": "10 mm"}, operation="join",
             targets=["box1"])
try:
    plate()
except HandEdited as e:
    print(e.edits)                   # {'extra': 'deleted'}: not the script's
plate(take_over=True)                # make it exactly what the script says
```

`HandEdited.edits` names the hand-made features that a build would change
or delete. You can fold them into the script, or pass `take_over=True` to
build over them; `ryucad undo` takes that back.

## What it doesn't have

- **build123d's algebra mode and CadQuery chains.** Calls outside
  `with BuildPart(...)` raise `NotSupported`, naming builder mode.
- **Any other build123d name.** `from ryucad.build import Ellipse` (or
  `loft`, `export_step`, …) raises `NotSupported` with the ryucad way to do
  it.
- **The raw escape.** `p.add({"type": "shell", ...})` records any
  `part.ensure` feature as given (`ryucad feature types` lists them), and
  selections inside it become queries.
