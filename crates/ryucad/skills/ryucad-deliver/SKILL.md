---
name: ryucad-deliver
description: "Use when exporting a ryucad part or assembly (STEP, STL, 3MF, USD), making a drawing with views and a PDF, releasing a revision, reading and merging changes to ryucad files in Git, or packaging a part for JLCCNC or JLC3DP."
---

# Delivering a model

## Export

```sh run=empty
ryucad init --unit mm
ryucad part create plate
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad export plate --out plate.step
ryucad export plate --out plate.stl
ryucad export plate --out plate.3mf
```

The format comes from `--out`'s extension. STEP takes `--schema ap214` and
`--unit m`, and STL takes `--chord` and `--angle`. An assembly exports whole.

| To | Read |
|---|---|
| Every format and its options | `references/export.md` (`ryucad docs export`) |
| A drawing: views, dimensions, lint, PDF | `references/drawings.md` (`ryucad docs drawings`) |
| Git diff and merge, and releases | `references/git-and-releases.md` (`ryucad docs git-and-releases`) |
| A manufacturing package for JLCCNC or JLC3DP | `references/manufacture.md` (`ryucad docs manufacture`) |
