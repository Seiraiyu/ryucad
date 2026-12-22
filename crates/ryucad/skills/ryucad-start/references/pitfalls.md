# Pitfalls in this version

Each line names the issue that tracks it. Every recipe repeats the pitfalls
it meets.

- **Edges and faces are picked by name only** (#1636): no query by geometry yet; read `inspect` and choose by `curve`, `surface` and `origin` (see `ryucad docs edges-and-faces`).
- **A negative coordinate list is read as a flag** (#1641): write `--origin=-40,-40,0`, with `=`.
- **Primitives are placed by their corner, not their centre** (#1641): give a centred box `--origin=-w/2,-d/2,0`.
- **A sketch takes one of a plane, a placement and a face** (#1641): for a plane at an offset, give a placement (`--origin 0,0,10 --z 0,0,1`).
- **`render` draws the sketches features use** (#1641): add `--no-sketches` for a render you check the part by.
