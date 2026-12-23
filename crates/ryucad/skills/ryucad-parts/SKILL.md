---
name: ryucad-parts
description: "Use when building or editing a solid part's features with ryucad: boxes and cylinders, sketches on planes and faces, extrudes and cuts, holes on a face (counterbored, tapped, coaxial with a boss), bolt-circle and linear patterns, fillets and chamfers on chosen edges, shells and sheet metal."
---

# Building a part

The loop is `ryucad docs start`'s: write, rebuild, check, render (which
leaves out the sketches features consume). For more than a few features, write the part as one
`part.ensure` in Python (`ryucad docs python`). The fields are the same as
here.

## The features

| Type | Makes | Flags that matter |
|---|---|---|
| `box`, `cylinder`, `cone`, `sphere`, `torus` | a primitive, placed by its corner or base, or by `--align` | `--param`, `--radius`, `--origin`, `--align`, `--z`, `--x`, `--operation join\|cut`, `--target` |
| `sketch` | points, lines, arcs, circles on a plane or a face | `--plane`, `--face`, `--face-origin ""`, then `ryucad sketch edit` |
| `extrude`, `revolve` | a solid from a sketch's loops | `--sketch`, `--length`, `--extent`, `--operation` |
| `hole` | holes at sketch points, places or coaxial with an edge | `--sketch`, `--coaxial`, `--diameter`, `--depth`, `--form`, `--spec` |
| `pattern` | copies of holes, cuts and joins | `--seed`, `--form linear\|circular\|mirror`, `--count`, `--axis`, `--angle` |
| `fillet`, `chamfer` | rounds and bevels on edges | `--radius`/`--d`, `--edge` (repeat, or `query:type=line parallel=z`), `--groups` |
| `shell` | a hollowed solid | `--target`, `--thickness`, `--open` |

`--align center,center,min` places a box by its centre on x and y and its
base on z; per axis `min`, `center` or `max` of its extent sits at
`--origin`. A box defaults to its corner, a cylinder or cone to its axis and
base, a sphere or torus to its centre.

An `insert` (`--of <part>`) brings another part's solids in, each keyed
`<insert>/<source key>` at any depth: `ryucad mass s/brkt/b/blade` weighs
one, `<part>/<key>/<name>` names its face for `measure` or `appearance set`,
and `ryucad inspect <part> <insert>` lists its faces and edges (the part's
own `inspect` lists it briefly).

`ryucad feature types` lists every type's fields. `ryucad feature add --help`
explains every flag.

## A typical part, in order

1. The base solid: a primitive, or a sketch and an extrude.
2. Bosses and ribs, joined to it (`--operation join --target <base>`).
3. Holes: on a face through a sketch, or coaxial with a boss's edge.
4. Patterns of the holes.
5. Fillets and chamfers last: they name edges that the steps above make.

Rebuild after each step. A feature written is not a feature built.

## Recipes

| To | Read |
|---|---|
| Sketch on a plane or a face, and extrude | `references/sketches.md` (`ryucad docs sketches`) |
| Drill a hole into a face; counterbore, tap; a bore through a boss; which way a hole goes | `references/holes.md` (`ryucad docs holes`) |
| Bolt circles and grids | `references/patterns.md` (`ryucad docs patterns`) |
| Find the face or edge you mean in `inspect` | `references/edges-and-faces.md` (`ryucad docs edges-and-faces`) |
| Fillet the edges where a boss meets a plate; chamfer | `references/blends.md` (`ryucad docs blends`) |
| Sheet-metal brackets | `references/sheet-metal.md` (`ryucad docs sheet-metal`) |
| Raised or engraved lettering; a text placed by its bounds | `references/lettering.md` (`ryucad docs lettering`) |

Pitfalls these recipes meet are in each, and all of them in `ryucad docs pitfalls`.
