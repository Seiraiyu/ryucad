# Sketches and extrudes

A sketch lies on a plane (`--plane xy|yz|zx`), at a placement (`--origin`,
`--z`, `--x`), or on a planar face (`--face`). Give one of the three.

```sh run=empty
ryucad init --unit mm
ryucad part create bracket
ryucad feature add bracket sketch --id profile --plane xy
ryucad sketch edit bracket profile '[{"op": "add", "type": "point", "id": "a", "at": [0, 0]}, {"op": "add", "type": "point", "id": "b", "at": [60, 0]}, {"op": "add", "type": "point", "id": "c", "at": [60, 40]}, {"op": "add", "type": "point", "id": "d", "at": [0, 40]}, {"op": "add", "type": "line", "start": "a", "end": "b"}, {"op": "add", "type": "line", "start": "b", "end": "c"}, {"op": "add", "type": "line", "start": "c", "end": "d"}, {"op": "add", "type": "line", "start": "d", "end": "a"}, {"op": "add", "type": "point", "id": "o", "at": [30, 20]}, {"op": "add", "type": "circle", "id": "hole", "center": "o", "r": 8}]'
ryucad feature add bracket extrude --id body --sketch profile --length 6
ryucad rebuild bracket
```

- A circle inside a closed loop is a hole through the extrude.
- `ryucad sketch edit --help` lists every op, entity, constraint and
  dimension. `ryucad sketch solve` tries ops without writing.
- A cut from an existing solid: `--operation cut --target body`.
- For a plane at an offset: `--plane xy --offset 10mm` (a quantity or a
  parameter); it is written as the placement it makes, and `feature show`
  shows that placement.
