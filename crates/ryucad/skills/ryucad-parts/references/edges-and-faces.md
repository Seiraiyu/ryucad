# Picking faces and edges from inspect

Features name faces and edges as `<part>/<solid>/<name>`. The solid is the
feature that founded it, and the name is stable: it survives edits to sizes
and parameters. There is no query by geometry yet (#1636), so you choose from
`inspect`.

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing cylinder --id boss --radius 25 --param height=30 --origin 0,0,10 --operation join --target flange
ryucad inspect housing
```

In the answer, `result.bodies[0]` has:

- `faces[]`: `name`, `surface` (`type` plane, cylinder…; a plane's
  `frame.origin` and `frame.z`, its outward normal), and `origin.feature`,
  the feature that made the face;
- `edges[]`: `name`, `curve` (`type` line with `origin` and `dir`; circle
  with `frame.origin`, `frame.z` and `radius`), `faces` (the two it joins),
  and `origin.feature`.

All in metres, each beside its text in the project's unit (`radius_value`
`"25 mm"`, `origin_value` `"(0 mm, 0 mm, 10 mm)"`). How to choose:

| You want | Look for |
|---|---|
| The top face of the flange | a plane, `frame.z` = [0, 0, 1], `frame.origin` z = 0.01, `origin.feature` flange |
| The edge where the boss meets the flange | a circle, `radius` 0.025, `frame.origin` z = 0.01 |
| The boss's top edge | a circle, `radius` 0.025, `frame.origin` z = 0.04 |
| A vertical edge of the flange | a line, `dir` [0, 0, 1] |

One entity alone, to confirm:

```sh run=empty
ryucad inspect housing --entity a3ef3039b198fbc17fcc1f31f65a05b3
```

In Python, filter the list instead of reading it: `ryucad docs python`.
