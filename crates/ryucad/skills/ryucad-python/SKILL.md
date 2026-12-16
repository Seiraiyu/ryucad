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

TOP = "3c6abb8b056a30e104ca301d87dab6ce"   # the flange's top face, from inspect

def housing(width="80 mm", bore="30 mm"):
    return ryucad.op(
        "part.ensure",
        part="housing",
        params={"w": width, "bore_d": bore},
        features=[
            {"id": "flange", "type": "box",
             "params": {"x": "w", "y": "w", "z": "10 mm"},
             "placement": {"origin": ["-w / 2", "-w / 2", "0 mm"]}},
            {"id": "boss", "type": "cylinder", "operation": "join", "targets": ["flange"],
             "params": {"radius": "25 mm", "height": "30 mm"},
             "placement": {"origin": ["0 mm", "0 mm", "10 mm"]}},
            {"id": "bolt-sketch", "type": "sketch",
             "face": f"housing/flange/{TOP}", "face_origin": "",
             "ops": [{"op": "add", "type": "point", "id": "p1", "at": ["30 mm", "30 mm"]}]},
            {"id": "bolt", "type": "hole", "sketch": "bolt-sketch", "form": "counterbore",
             "diameter": "6.6 mm", "counterbore": {"diameter": "11 mm", "depth": "4 mm"},
             "depth": "through_all"},
            {"id": "bolts", "type": "pattern", "features": ["bolt"], "form": "circular",
             "axis": "z", "count": 4, "angle": "360 deg"},
        ],
    )

with ryucad.connect(".") as cad:
    answer = cad.batch([housing()])
    print(answer["parts"])                       # {'housing': {'status': 'created', ...}}
    assert answer["rebuild"]["failed"] == 0, answer["rebuild"]
    print(cad.call("mass", of="housing")["parts"][0]["volume"]["value"])
    again = cad.batch([housing(width="90 mm")])  # only the parameters change
    print(again["parts"]["housing"]["status"])   # updated
```

- **Names are stable.** Build once, `inspect`, and put face and edge names in
  the script. They survive parameter changes.
- **Always send the whole feature list.** An empty `features` deletes the part
  (#1639).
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

## More

| To | Read |
|---|---|
| The shapes of the ops a build uses | `references/ops.md` (`ryucad docs ops`) |
| Errors as exceptions, and their fixes | `references/errors.md` (`ryucad docs python/errors`) |
| The loop and the CLI | `ryucad docs start` |
