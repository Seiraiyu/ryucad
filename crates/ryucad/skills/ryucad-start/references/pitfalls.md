# Pitfalls in this version

Each line names the issue that tracks it. Every recipe repeats the pitfalls
it meets.

- **A `--coaxial` hole on a circular edge drills away from the solid** (#1633): the write is accepted and `rebuild` answers `rebuild_failed`, whose feature error is `invalid_extent`; add `--reverse` when the edge's circle faces out of the material.
- **`--face` is ignored when `--coaxial` is given** (#1634): the hole's direction comes from the edge alone; choose the edge on the face you mean to drill.
- **`feature edit --reverse` is refused on a hole** (#1635): `invalid_param`; delete the hole and add it again with `--reverse`.
- **Edges and faces are picked by name only** (#1636): no query by geometry yet; read `inspect` and choose by `curve`, `surface` and `origin` (see `ryucad docs edges-and-faces`).
- **`inspect`, `holes` and `mass` answer in metres in a millimetre project** (#1637): read `value` where there is one, else multiply `m` by 1000.
- **A `part.ensure` with an empty `features` list deletes the whole part** (#1639): always send the full list; never an empty one to mean "leave it".
- **A negative coordinate list is read as a flag** (#1641): write `--origin=-40,-40,0`, with `=`.
- **Primitives are placed by their corner, not their centre** (#1641): give a centred box `--origin=-w/2,-d/2,0`.
- **A sketch takes one of a plane, a placement and a face** (#1641): for a plane at an offset, give a placement (`--origin 0,0,10 --z 0,0,1`).
- **`render` draws the sketches features use** (#1641): add `--no-sketches` for a render you check the part by.
