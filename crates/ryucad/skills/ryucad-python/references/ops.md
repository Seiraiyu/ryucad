# Request shapes

A batch op is `{"method": M, "params": {…}}`, and `ryucad.op(M, **params)`
builds one. `ryucad --print-request <any command>` prints the op that command
sends.

## part.ensure

```json op=part.ensure
{"part": "plate", "params": {"w": "60 mm"}, "features": [{"id": "base", "type": "box", "params": {"x": "w", "y": "40 mm", "z": "8 mm"}}]}
```

## feature.add and feature.edit

```json op=feature.add
{"part": "plate", "type": "box", "id": "base", "params": {"x": "60 mm", "y": "40 mm", "z": "8 mm"}}
```

## param.set

```json op=param.set
{"part": "plate", "name": "w", "value": "70 mm"}
```

## Reading

`inspect` (`part`), `mass` (`of`), `rebuild` (`part`), `check`,
`feature.list` (`part`): `cad.call("mass", of="plate")`. If a call is refused
with `invalid_document: unknown field`, the message lists the fields it takes.
