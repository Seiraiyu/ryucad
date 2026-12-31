---
name: ryucad-assemblies
description: "Use when putting ryucad parts together into an assembly: inserting parts as instances, mates (fastened, revolute, cylindrical, slider), solving them, checking interference and clearance, a bill of materials, motion."
---

# Assemblies

An assembly is a part whose features place other parts: `instance` features,
held by `mate` features.

```sh run=empty
ryucad init --unit mm
ryucad part create plate
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad part create pin
ryucad feature add pin cylinder --id rod --radius 3 --param height=20
ryucad part create --assembly kit
ryucad feature add kit instance --id p --of plate --fixed
ryucad feature add kit instance --id q --of pin --origin 30,20,8
ryucad assembly solve kit
ryucad interference kit
ryucad bom kit
```

- To show the person the whole thing, `ryucad focus --project`; the answer's
  `tops` name the top assemblies.
- `--fixed` holds one instance still. Fix one in every assembly.
- `assembly solve` solves the mates and writes nothing. `assembly move`
  moves an instance.
- `interference` lists pairs that share volume. `clearance` gives the gap
  between two.
- `fasteners check` finds holes with no screw; `fasteners place --all
  --screw <SERIES>` places screws, washers and nuts in them.
- `bom` is the bill of materials. `bom kit --prices --out kit.xlsx` writes
  it as a workbook: the indented and the flat BOM, and a JLCMC sheet ready
  for JLCMC's Upload BOM. `ryucad export kit --out kit.step` writes the
  whole assembly.
- A part placed only for fit (the stock a machine acts on, the wall it
  mounts to) is a reference: `ryucad props set <part> role=reference`.
  It still mates, interferes and renders, but `bom` lists it under
  `references`, not as a line, and it needs no part number to release.

| To | Read |
|---|---|
| Mates, and naming the faces they join | `references/mates.md` (`ryucad docs mates`) |
| Interference, clearance, motion and fastener checks | `references/checks.md` (`ryucad docs checks`) |
| Bought parts: the catalogue, search, place by part number, prices | `references/components.md` (`ryucad docs components`) |
