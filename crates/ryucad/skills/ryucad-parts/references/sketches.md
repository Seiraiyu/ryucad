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

## A revolve: a stepped pin

Draw the half profile on a plane through the axis and turn it about a line
of the sketch. On `--plane yz` the sketch's x is the part's y and its y is
the part's z, so a profile against the sketch's y axis turns about the
part's z axis.

```sh run=pin
ryucad init --unit mm
ryucad part create pin
ryucad feature add pin sketch --id profile --plane yz
ryucad sketch edit pin profile '[{"op": "add", "type": "point", "id": "a", "at": [0, 0]}, {"op": "add", "type": "point", "id": "b", "at": [5, 0]}, {"op": "add", "type": "point", "id": "c", "at": [5, 20]}, {"op": "add", "type": "point", "id": "d", "at": [3, 20]}, {"op": "add", "type": "point", "id": "e", "at": [3, 30]}, {"op": "add", "type": "point", "id": "f", "at": [0, 30]}, {"op": "add", "type": "line", "start": "a", "end": "b"}, {"op": "add", "type": "line", "start": "b", "end": "c"}, {"op": "add", "type": "line", "start": "c", "end": "d"}, {"op": "add", "type": "line", "start": "d", "end": "e"}, {"op": "add", "type": "line", "start": "e", "end": "f"}, {"op": "add", "type": "line", "id": "axis", "start": "f", "end": "a"}]'
ryucad feature add pin revolve --id body --sketch profile --axis axis --angle full
ryucad rebuild pin
ryucad mass pin
```

- `--axis` names a line of the sketch, here the profile's own edge on the
  centre line, or a straight edge in the sketch's plane
  (`<part>/<feature>/<name>`). The profile must not cross it.
- `--angle full` is a whole turn; `--angle 90` (degrees) or `"90 deg"`
  turns part of one.
- The pin is ⌀10 for 20 mm and ⌀6 for 10 mm above it, so `mass` reads
  π(5² × 20 + 3² × 10) ≈ 1853.5 mm³.
