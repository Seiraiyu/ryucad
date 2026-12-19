# Field nodes

A field feature's `node` is a tree of these, each an object with `"node"`
naming it. Lengths are quantities (`"1 mm"`) or expressions.

| Node | Fields | What it is |
|------|--------|------------|
| `tpms` | `kind` (gyroid, schwarz_p, diamond), `cell`, `phase` | a triply periodic surface's function, unbounded |
| `sheet` | `of`, `thickness` | a wall of that thickness round `of`'s zero |
| `solid` | `of`, `level` | `of`'s inside, below `level` |
| `box` | `size`, `placement` | a box, centred on its placement |
| `ball` | `radius`, `placement` | a ball |
| `cylinder` | `radius`, `height`, `placement` | a cylinder |
| `half_space` | `placement` | everything below its placement's xy plane |
| `distance` | `body` or `faces`, `side`, `chord` | the distance to a solid (signed) or to faces (`"side": "unsigned"`) |
| `union`, `intersect` | `of` (a list) | min, max |
| `subtract` | `from`, `minus` | `from` without `minus` |
| `blend` | `op`, `of`, `radius` | a smooth union, intersection or subtraction |
| `offset` | `of`, `by` | `of` grown by `by` (negative shrinks) |
| `shell` | `of`, `thickness`, `side` | a skin of `of`, inside it or (`"side": "outside"`) outside |
| `field` | `id` | another field feature's tree, reused |

A distance to faces is unsigned: offset it to make a slab of their shape,
here 1 mm on either side of a block's top (the face at z = 5, by its name
from `ryucad inspect p`).

```sh run=empty
ryucad init --unit mm
ryucad part create p
ryucad feature add p box --id b --param x=20 --param y=10 --param z=5
ryucad feature add p field --id slab --resolution 0.5mm --node '{"node": "offset", "by": "1 mm", "of": {"node": "distance", "side": "unsigned", "faces": ["p/b/252d5941104010df3739491e56c03106"]}}'
ryucad rebuild p
```
