# Request shapes

A batch op is `{"method": M, "params": {…}}`, and `ryucad.op(M, **params)`
builds one. `ryucad --print-request <any command>` prints the op that command
sends.

## part.ensure

```json op=part.ensure
{"part": "plate", "params": {"w": "60 mm"}, "features": [{"id": "base", "type": "box", "params": {"x": "w", "y": "40 mm", "z": "8 mm"}}]}
```

A feature's fields are the CLI's flags, but not always by the same name:
`--seed bolt` is `"features": ["bolt"]`, and a hole's `--coaxial` and
`--reverse` go in `places`. Run the CLI command with `--print-request` to see
where each flag lands.

An empty `features` over a part that has features is refused
`ensure_empties_part`; add `"empty": true` to clear the part on purpose.
A declared feature that would change nothing (a hole whose every point
misses) is refused `operation_no_effect`; `"allow_no_effect": true` on it,
or on the ensure for every feature, writes it anyway.

## A coaxial hole: a bearing seat

A stepped bore down a boss: a counterbore hole on the boss's top edge,
drilled into the material from its top face, both picked by geometry
(`ryucad docs edges-and-faces`).

```json op=part.ensure
{"part": "housing", "features": [{"id": "flange", "type": "box", "params": {"x": "80 mm", "y": "80 mm", "z": "10 mm"}, "placement": {"origin": ["-40 mm", "-40 mm", "0 mm"]}}, {"id": "boss", "type": "cylinder", "operation": "join", "targets": ["flange"], "params": {"radius": "25 mm", "height": "30 mm"}, "placement": {"origin": ["0 mm", "0 mm", "10 mm"]}}, {"id": "seat", "type": "hole", "form": "counterbore", "diameter": "30 mm", "counterbore": {"diameter": "40 mm", "depth": "12 mm"}, "depth": "through_all", "places": {"a": {"coaxial": "query:type=circle radius=25mm z=max", "face": "query:type=plane normal=+z z=max"}}}]}
```

## A chamfer

A chamfer's groups each name their `form` (`equal` with `d`; `distances`
and `distance_angle` are in `ryucad docs blends`). The CLI fills in `equal`
for you, but a request has to say it.

```json op=part.ensure
{"part": "plate", "features": [{"id": "base", "type": "box", "params": {"x": "40 mm", "y": "40 mm", "z": "10 mm"}}, {"id": "top-edges", "type": "chamfer", "groups": [{"form": "equal", "d": "1 mm", "edges": ["query:type=line z=10mm"]}]}]}
```

## feature.add and feature.edit

```json op=feature.add
{"part": "plate", "type": "box", "id": "base", "params": {"x": "60 mm", "y": "40 mm", "z": "8 mm"}}
```

## param.set

```json op=param.set
{"part": "plate", "parameters": {"w": "70 mm"}}
```

## Reading

`inspect` (`part`), `mass` (`of`), `rebuild` (`part`), `check`,
`feature.list` (`part`): `cad.call("mass", of="plate")`. If a call is refused
with `invalid_document: unknown field`, the message lists the fields it takes.
