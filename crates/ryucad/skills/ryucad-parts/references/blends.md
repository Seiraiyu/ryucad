# Fillets and chamfers

Blends go last: they name edges the features before them made.

## The edge where a boss meets a plate

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing cylinder --id boss --radius 25 --param height=30 --origin 0,0,10 --operation join --target flange
ryucad feature add housing fillet --id root --radius 3 --edge housing/flange/a3ef3039b198fbc17fcc1f31f65a05b3
ryucad rebuild housing
```

The edge is the circle of radius 0.025 at z = 0.01 (`ryucad docs
edges-and-faces`). Repeat `--edge` for more. Tangent edges join by default
(`--propagate false` stops that).

## Several sizes in one feature

```sh run=empty
ryucad feature add housing fillet --id outer --groups '[{"radius": "2 mm", "edges": ["housing/flange/c43382c89b665286f2cea4b66f96a9bb"]}, {"radius": "4 mm", "edges": ["housing/flange/9ea6d6cc046b9b6be9ebf4cf19c713c2"]}]'
ryucad rebuild housing
```

## A chamfer

```sh run=empty
ryucad feature add housing chamfer --id top-edge --d 1 --edge housing/flange/9567bf784a42365748cb14eb3559d858
ryucad rebuild housing
ryucad check housing
```

## A chamfer in a file or a `part.ensure`

The CLI's `--d 1` means the `equal` form. In a feature file or a
`part.ensure` a chamfer is a list of groups, and each group names its
`form`: `equal` takes `d`, `distances` takes `d1`, `d2` and the `face` that
`d1` is measured on, and `distance_angle` takes `d`, `angle` and that
`face`. A group without `form` is refused `invalid_document`.

```python run=empty
import ryucad

features = [
    {"id": "base", "type": "box", "params": {"x": "40 mm", "y": "40 mm", "z": "10 mm"}},
    {"id": "top-edges", "type": "chamfer", "groups": [
        {"form": "equal", "d": "1 mm", "edges": ["query:type=line z=10mm"]}]},
]
with ryucad.connect(".") as cad:
    answer = cad.batch([ryucad.op("part.ensure", part="plate", features=features)])
    assert answer["rebuild"]["failed"] == 0, answer["rebuild"]
    print(cad.call("mass", of="plate")["parts"][0]["volume"]["value"])  # 15921.33333 mm^3
    assert cad.call("check")["passed"]
```

`ryucad blends housing` lists the blends a part has. `delete_blend` and
`resize_blend` change them later and keep their names.
