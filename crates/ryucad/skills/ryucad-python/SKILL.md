---
name: ryucad-python
description: "Use when scripting a ryucad build in Python, building a part with more than a few features, building several parts, or rebuilding parts from parameters, or writing a part in build123d's builder idiom (ryucad.build): pip install ryucad, one part.ensure per part in one batch, reading answers, errors, and the request shapes."
---

# Building with the Python client

One `part.ensure` declares a whole part: its parameters and its full, ordered
feature list. Sent in one `batch`, it writes only what differs, rebuilds once,
and is one undo step. Run it again with changed parameters and it rewrites
only those.

## Install, at ryucad's version

```bash
pip install ryucad=={{pip_version}}
ryucad version
python -c "import ryucad; print(ryucad.__version__)"
```

The client runs the `ryucad` it finds (`RYUCAD_EXE`, `PATH`, then
`~/.ryucad/bin`) and ships none. The two versions should match.

## A part in one batch

The project must exist first:

```sh run=empty
ryucad init --unit mm
```

```python run=empty
import ryucad

def housing(width="80 mm", holes=True):
    """The whole part, every time: one part.ensure with its full feature list."""
    features = [
        {"id": "flange", "type": "box",
         "params": {"x": "w", "y": "w", "z": "10 mm"},
         "placement": {"origin": ["-w / 2", "-w / 2", "0 mm"]}},
        {"id": "boss", "type": "cylinder", "operation": "join", "targets": ["flange"],
         "params": {"radius": "25 mm", "height": "30 mm"},
         "placement": {"origin": ["0 mm", "0 mm", "10 mm"]}},
    ]
    if holes:
        features += [
            # The flange's top face, by geometry: a plane facing +z at 10 mm.
            {"id": "bolt-sketch", "type": "sketch",
             "face": "query:type=plane normal=+z z=10mm", "face_origin": "",
             "ops": [{"op": "add", "type": "point", "id": "p1", "at": ["30 mm", "30 mm"]}]},
            {"id": "bolt", "type": "hole", "sketch": "bolt-sketch", "form": "counterbore",
             "diameter": "6.6 mm", "counterbore": {"diameter": "11 mm", "depth": "4 mm"},
             "depth": "through_all"},
            {"id": "bolts", "type": "pattern", "features": ["bolt"], "form": "circular",
             "axis": "z", "count": 4, "angle": "360 deg"},
            # Where the boss meets the flange.
            {"id": "root", "type": "fillet", "groups": [{"radius": "3 mm",
             "edges": ["query:type=circle radius=25mm z=10mm"]}]},
        ]
    return ryucad.op("part.ensure", part="housing", params={"w": width}, features=features)

with ryucad.connect(".") as cad:
    # 1. The whole part in one batch: each query reads what the features before it built.
    answer = cad.batch([housing()])
    assert answer["rebuild"]["failed"] == 0, answer["rebuild"]
    print(answer["parts"])                        # {'housing': {'status': 'created', ...}}
    print(cad.call("mass", of="housing")["parts"][0]["volume"]["value"])
    # 2. Change a parameter: the same ensure, only what differs is written.
    again = cad.batch([housing(width="90 mm")])
    print(again["parts"]["housing"]["status"])    # updated
```

- **A `query:` is written as names.** It is resolved when the feature is
  written, against the part as the features before it leave it, and the
  file keeps the stable names it matched, which survive parameter changes.
  `ryucad docs edges-and-faces` lists the terms.
- **Always send the whole feature list.** One left out is deleted. An empty
  `features` over a part that has features is refused `ensure_empties_part`;
  pass `empty=True` to clear a part on purpose.
- **Check `answer["rebuild"]["failed"]`.** A batch can be written and still
  fail to build a feature.
- Each feature's fields are `feature add`'s, by their file names: `ryucad
  feature types`. To get one op exactly, run the CLI command with
  `--print-request` and paste its `params`.

## Picking in code

`inspect` takes the same queries: `cad.call("inspect", part="housing",
edges="type=circle radius=25mm")["matches"]` lists each match with its
`reference` and `centre`. A query that matches nothing is refused
`reference_query_empty` in a feature; in a field that takes one reference,
one that matches several is refused `reference_query_ambiguous` with
`details["matches"]`.

## A rounded pocket

A sensor manifold (#1665): its four vertical edges filleted, and a 40 x 26
mm pocket with R4 corners cut 8 mm deep. Fix the pocket's eight tangent
points, leave each arc's centre free and hold its radius: fixing a centre
too says again what its ends and radius say, and is refused
`sketch_overconstrained`, naming the fix to leave out.

```python run=empty
import ryucad

def pt(i, x, y):
    return {"op": "add", "type": "point", "id": i, "at": [f"{x} mm", f"{y} mm"]}

def pocket():
    ends = {"a": (24, 12), "b": (56, 12), "c": (60, 16), "d": (60, 34),
            "e": (56, 38), "f": (24, 38), "g": (20, 34), "h": (20, 16)}
    centres = {"o1": (56, 16), "o2": (56, 34), "o3": (24, 34), "o4": (24, 16)}
    ops = [pt(i, *xy) for i, xy in {**ends, **centres}.items()]
    for i, (s, e) in enumerate([("a", "b"), ("c", "d"), ("e", "f"), ("g", "h")], 1):
        ops.append({"op": "add", "type": "line", "id": f"l{i}", "start": s, "end": e})
    for i, (o, s, e) in enumerate([("o1", "b", "c"), ("o2", "d", "e"), ("o3", "f", "g"), ("o4", "h", "a")], 1):
        ops.append({"op": "add", "type": "arc", "id": f"r{i}", "center": o, "start": s, "end": e})
        ops.append({"op": "add", "type": "radius", "a": f"r{i}", "value": "4 mm"})
    ops += [{"op": "add", "type": "fix", "id": f"fix-{p}", "a": p} for p in ends]
    return ops

def manifold(width):
    return ryucad.op("part.ensure", part="manifold", params={"w": width}, features=[
        {"id": "stock", "type": "box", "params": {"x": "w", "y": "50 mm", "z": "24 mm"}},
        {"id": "round", "type": "fillet", "groups": [{"radius": "2 mm",
         "edges": ["query:type=line parallel=z feature=stock"]}]},
        {"id": "outline", "type": "sketch", "face": "query:type=plane normal=+z z=max",
         "face_origin": "", "ops": pocket()},
        {"id": "pocket", "type": "extrude", "sketch": "outline", "extent": {"length": "8 mm"},
         "reverse": True, "operation": "cut", "targets": ["stock"]},
    ])

with ryucad.connect(".") as cad:
    for width in ["80 mm", "90 mm"]:
        answer = cad.batch([manifold(width)])
        assert answer["rebuild"]["failed"] == 0, answer["rebuild"]
        rounds = cad.call("inspect", part="manifold", faces="type=cylinder radius=2mm")
        assert rounds["count"] == 4, rounds    # the four fillets, still attached
```

## More

| To | Read |
|---|---|
| A part in build123d's builder idiom (`ryucad.build`) | `references/build.md` (`ryucad docs python/build`) |
| The shapes of the ops a build uses | `references/ops.md` (`ryucad docs ops`) |
| Errors as exceptions, and their fixes | `references/errors.md` (`ryucad docs python/errors`) |
| The loop and the CLI | `ryucad docs start` |
