---
name: ryucad-python
description: "Use when scripting a ryucad build in Python, building a part with more than a few features, building several parts, or rebuilding parts from parameters: pip install ryucad, one part.ensure per part in one batch, reading answers, errors, and the request shapes."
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

def housing(width="80 mm", holes=True, top=None):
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
            {"id": "bolt-sketch", "type": "sketch",
             "face": f"housing/flange/{top}", "face_origin": "",
             "ops": [{"op": "add", "type": "point", "id": "p1", "at": ["30 mm", "30 mm"]}]},
            {"id": "bolt", "type": "hole", "sketch": "bolt-sketch", "form": "counterbore",
             "diameter": "6.6 mm", "counterbore": {"diameter": "11 mm", "depth": "4 mm"},
             "depth": "through_all"},
            {"id": "bolts", "type": "pattern", "features": ["bolt"], "form": "circular",
             "axis": "z", "count": 4, "angle": "360 deg"},
        ]
    return ryucad.op("part.ensure", part="housing", params={"w": width}, features=features)

def top_face(cad):
    """The flange's top face: a plane facing +z at z = 10 mm (frame.origin is in metres; origin_value is its text in mm)."""
    body = cad.call("inspect", part="housing")["bodies"][0]
    return next(f["name"] for f in body["faces"]
                if f["origin"]["feature"] == "flange"
                and f["surface"]["type"] == "plane"
                and f["surface"]["frame"]["z"] == [0.0, 0.0, 1.0]
                and abs(f["surface"]["frame"]["origin"][2] - 0.010) < 1e-9)

with ryucad.connect(".") as cad:
    # 1. The base, so there are faces to name.
    cad.batch([housing(holes=False)])
    # 2. Name the face from inspect, then the whole part in one batch.
    top = top_face(cad)
    answer = cad.batch([housing(top=top)])
    assert answer["rebuild"]["failed"] == 0, answer["rebuild"]
    print(answer["parts"])                        # {'housing': {'status': 'updated', ...}}
    print(cad.call("mass", of="housing")["parts"][0]["volume"]["value"])
    # 3. Change a parameter: the same ensure, only what differs is written.
    again = cad.batch([housing(width="90 mm", top=top)])
    print(again["parts"]["housing"]["status"])    # updated
```

- **Names are stable.** A face's name survives parameter changes, so once
  `top_face` has found it, the same name works for every rebuild. Pick faces
  and edges by what `inspect` says of them (type, normal, position), never by
  a name copied from another project.
- **Always send the whole feature list.** One left out is deleted. An empty
  `features` over a part that has features is refused `ensure_empties_part`;
  pass `empty=True` to clear a part on purpose.
- **Check `answer["rebuild"]["failed"]`.** A batch can be written and still
  fail to build a feature.
- Each feature's fields are `feature add`'s, by their file names: `ryucad
  feature types`. To get one op exactly, run the CLI command with
  `--print-request` and paste its `params`.

## Picking edges in code

```python run=empty
import ryucad

with ryucad.connect(".") as cad:
    body = cad.call("inspect", part="housing")["bodies"][0]
    circles = [e for e in body["edges"] if e["curve"]["type"] == "circle"]
    root = min(circles, key=lambda e: e["curve"]["frame"]["origin"][2])
    print("where the boss meets the flange:", root["name"])
```

Then add `{"id": "root", "type": "fillet", "groups": [{"radius": "3 mm",
"edges": [f"housing/flange/{name}"]}]}` to the list and send the ensure again.
The middle of the name is the solid, named for the feature that founded it
(`flange`), never the edge's `origin.feature` (`boss`, `seat`): see
`ryucad docs edges-and-faces`.

## More

| To | Read |
|---|---|
| The shapes of the ops a build uses | `references/ops.md` (`ryucad docs ops`) |
| Errors as exceptions, and their fixes | `references/errors.md` (`ryucad docs python/errors`) |
| The loop and the CLI | `ryucad docs start` |
