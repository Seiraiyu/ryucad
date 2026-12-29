# Export formats

| Format | Command | Notes |
|---|---|---|
| STEP | `ryucad export p --out p.step` | `--schema ap214`, `--unit m`, `--rev <rev>` or `label:<L>` |
| STL | `ryucad export p --out p.stl` | `--chord 0.01mm`, `--angle 15deg`, `--ascii` |
| 3MF | `ryucad export p --out p.3mf` | as STL |
| USD | `ryucad export p --out p.usda` | `--no-brep`, `--no-mesh` |

```sh run=empty
ryucad init --unit mm
ryucad part create plate
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad export plate --out plate.step --schema ap214
ryucad export plate --out plate.stl --chord 0.01mm --angle 15deg
```

An export refuses (`export_failed`) when a feature fails in the part or in
anything it places, or when a part it places can't be read: `failing` lists
each, a part that can't be read with a null `feature`. Fix those.
`--skip-failing` writes the rest instead, and `skipped` lists what was left
out.

The answer gives `bytes` and `blake3`. `ryucad import <file.step>` brings STEP
in.
