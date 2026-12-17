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

`ryucad blends housing` lists the blends a part has. `delete_blend` and
`resize_blend` change them later and keep their names.
