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

The answer gives `bytes` and `blake3`. `ryucad import <file.step>` brings STEP
in.
