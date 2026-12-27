# Holes

## Into a face, through a sketch

Sketch on the face the hole enters, put a point where it goes, drill at the
sketch. The hole goes into the material, against the face's outward normal.

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing sketch --id bolt-sketch --face housing/flange/3c6abb8b056a30e104ca301d87dab6ce --face-origin ""
ryucad sketch edit housing bolt-sketch '[{"op": "add", "type": "point", "id": "p1", "at": ["30 mm", "30 mm"]}]'
ryucad feature add housing hole --id bolt --sketch bolt-sketch --form counterbore --diameter 6.6 --counterbore-diameter 11 --counterbore-depth 4 --depth through_all
ryucad rebuild housing
```

- The face's name came from `ryucad inspect housing`: the plane facing `+z`
  at z = 0.01 m (`ryucad docs edges-and-faces`).
- `--face-origin ""` puts the sketch's origin at the part's origin, projected
  onto the face, so the point's `at` is in part coordinates.
- `--face-origin centre` puts it at the centre of the face's box instead,
  the same centre the query terms `x`, `y` and `z` read: for a rectangle or
  a disc, its middle. A vertex's reference puts it at that corner.
- A tapped hole: `--spec "M6x1.0-6H THRU"` instead of the sizes;
  `ryucad hole derive --spec "M6x1.0-6H THRU"` shows what it derives.
- On a side face, the sketch's x and y run the face's way (on a face
  facing `-x`, x may run `+y` and y `-z`): `feature add`'s answer for the
  sketch gives its `frame`, as `ryucad sketch get` (or `sketch show`) does.
  A hole whose every point misses the part is refused
  `operation_no_effect`, each point in `skipped` with a `hint` naming the
  frame and its `at_m`; one that misses only some of its points warns
  `feature_no_effect` for those (#1944).

## Coaxial with a boss: a bore

A bore down the middle of a cylinder: `--coaxial` with one of its circular
edges.

```sh run=bore
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing cylinder --id boss --radius 25 --param height=30 --origin 0,0,10 --operation join --target flange
ryucad feature add housing hole --id bore --coaxial housing/flange/9567bf784a42365748cb14eb3559d858 --diameter 30 --depth through_all
ryucad rebuild housing
```

**Which way it goes.** A coaxial hole on a circular edge drills into the
material: from the edge's centre, the way along its axis the solid lies. On a
cylindrical face it starts at the face's first rim along its axis. `--reverse`
drills against the axis's own way (the circle's normal). A hole that would
drill away from every target is refused when written, `invalid_extent`, with
the place in `error.details.pointer`:

```sh run=bore expect-error=invalid_extent
ryucad feature add housing point --id lid --by coordinates --coordinates 20mm,0mm,40mm
ryucad feature add housing hole --id wrong --at housing/lid --diameter 5 --depth 5 --reverse
```

**From a face.** `--face` with `--coaxial` starts the hole flush on that
planar face, where the axis crosses it. `feature edit <part> <hole> --reverse`
turns a hole's places (`--place KEY` for one), or a sketch hole; `--reverse
false` turns them back.

```sh run=bore
ryucad feature edit housing bore --reverse
ryucad feature edit housing bore --reverse false
ryucad rebuild housing
ryucad check housing
```

**A bearing seat.** A stepped bore (a seat for the bearing's outer ring, a
smaller hole through the rest) is one coaxial counterbore hole: the
counterbore is the seat, its diameter and depth the bearing's, and the hole
the through bore. Here the plain bore becomes one:

```sh run=bore
ryucad feature delete housing bore
ryucad feature add housing hole --id seat --coaxial housing/flange/9567bf784a42365748cb14eb3559d858 --face housing/flange/aeed5960bdcb66207a671e26e1eded92 --form counterbore --diameter 30 --counterbore-diameter 40 --counterbore-depth 12 --depth through_all
ryucad rebuild housing
ryucad check housing
```

## Read the holes back

```sh run=bore
ryucad holes housing
```

Diameters and positions there are in metres, each beside its text in the
project's unit (`depth.drill_value`, `thread.pitch_value`).
