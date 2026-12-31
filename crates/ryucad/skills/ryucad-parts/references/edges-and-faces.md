# Picking faces and edges

Features name faces and edges as `<part>/<solid>/<name>`. The solid is the
feature that founded it, and the name is stable: it survives edits to sizes
and parameters. Pick them by geometry with a query, or by name from
`inspect`.

## By geometry

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing cylinder --id boss --radius 25 --param height=30 --origin 0,0,10 --operation join --target flange
ryucad inspect housing --edges 'type=circle radius=25mm z=10mm'
ryucad inspect housing --faces 'type=plane normal=+z z=max'
ryucad feature add housing fillet --id root --radius 3 --edge 'query:type=circle radius=25mm z=10mm'
ryucad feature add housing fillet --id corners --radius 2 --edge 'query:parallel=z feature=flange'
```

`inspect --edges` and `--faces` list what a query matches, each with its
`reference` and `centre`, sorted by reference. `query:<query>`, wherever a
reference is taken, is resolved when written: the file holds the names it
matched, never the query. In a list (a fillet's `--edge`) it stands for
every match; in one reference (a sketch's `--face`) it must match exactly
one, or it is refused `reference_query_ambiguous` with the matches.

| Term | Matches |
|---|---|
| `edge`, `face` | the kind, where neither the field (`edges`, `face`) nor `type` says |
| `type=` | inspect's types: `line`, `circle`, `ellipse`; `plane`, `cylinder`, `cone`, `sphere`, `torus`; `nurbs`, `other` |
| `radius=` | a circle's, cylinder's or sphere's radius |
| `length=` | a line's or circular arc's length |
| `normal=` | a plane face's outward normal: `+z`, `-x`, `[0, 1, 1]` |
| `axis=` | a circle's, cylinder's, cone's, sphere's or torus's axis, either way |
| `parallel=` | a line along it, a plane holding it, an axis along it |
| `x=`, `y=`, `z=` | the centre of the entity's box: a length, or `min`/`max` of the part's |
| `feature=` | made by that feature (`origin.feature` in inspect) |
| `solid=` | in that solid, by its founder |
| `one` | exactly one match, even where a list is taken: a tie is refused `reference_query_ambiguous` (inspect still lists every match) |

Lengths are in the project unit unless they say (`30mm`), and may be
parameters (`z=t`). Terms join with spaces or commas; a number's unit may
follow a space (`radius=25 mm`). Comparisons are within the kernel's
resolution, so `z=10mm` matches what is at 10 mm. In a list, a name matched
twice is written once.

A query reads the part as the features before the one being written leave
it, so one `batch` or `part.ensure` can make a box and fillet its edges.

## By name

`ryucad inspect housing` lists every face and edge. In the answer,
`result.bodies[0]` has:

- `faces[]`: `name`, `surface` (`type` plane, cylinder…; a plane's
  `frame.origin` and `frame.z`, its outward normal), and `origin.feature`,
  the feature that made the face;
- `edges[]`: `name`, `curve` (`type` line with `origin` and `dir`; circle
  with `frame.origin`, `frame.z` and `radius`), `faces` (the two it joins),
  and `origin.feature`.

All in metres, each beside its text in the project's unit (`radius_value`
`"25 mm"`, `origin_value` `"(0 mm, 0 mm, 10 mm)"`). One entity alone, to
confirm:

```sh run=empty
ryucad inspect housing --entity aeed5960bdcb66207a671e26e1eded92
```

In Python, the same queries go in `part.ensure`'s fields: `ryucad docs python`.
