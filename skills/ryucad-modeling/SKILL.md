---
name: ryucad-modeling
description: Model, edit and check a part with ryucad, the agent-driven CAD tool. Covers installing ryucad and its Python client, building each part as one declarative part.ensure, checking volume and holes against numbers worked out first, rendering, editing by parameters, and the known traps. Use when asked to model, build, change or check a mechanical part or CAD model with ryucad.
---

# Modeling a part with ryucad

ryucad is CAD built for agents. Every command prints one JSON document, a
part is a folder of feature files, and faces and edges have stable names that
survive a rebuild. This guide is built into the binary:

- `ryucad skill` prints this file.
- `ryucad skill ryucad-modeling reference.md` prints the request shapes, the
  edge filter and the trap table.
- `ryucad skill ryucad-modeling housing.json` prints a worked example: a
  flanged bearing housing as one `part.ensure`.

To keep it as a skill for your agent, write the three files into its skills
folder:

```sh
mkdir -p .claude/skills/ryucad-modeling
for f in SKILL.md reference.md housing.json; do
  ryucad skill ryucad-modeling "$f" > ".claude/skills/ryucad-modeling/$f"
done
```

## Install

```sh
curl -fsSL https://github.com/Seiraiyu/ryucad/releases/latest/download/install.sh | sh
pip install ryucad
```

On Windows, `irm https://github.com/Seiraiyu/ryucad/releases/latest/download/install.ps1 | iex`.
Keep the Python package at the version `ryucad version` reports (compare
`python -c "import ryucad; print(ryucad.__version__)"`): both are released
from the same tag. The package is a thin client that runs
`ryucad session --stdio`; it adds no second API, so the requests below are
the same from Python, from a batch file and from the CLI. It finds ryucad on
`PATH`, in `~/.ryucad/bin`, or where `RYUCAD_EXE` points.

## The loop

1. **Plan the numbers first.** Before any command, write the part's sizes as
   parameters and work out the volume you expect by hand, stage by stage for
   a complex part (a box, plus a cylinder, less a bore, and so on). That
   number is your test: a feature can build and report `ok` and still be the
   wrong shape.
2. **Make a project.** `ryucad init` in an empty folder. Bare numbers are
   millimetres.
3. **Build the whole part as one `part.ensure`.** It takes the ordered list
   of every feature, each with an `id`, and makes the part exactly that,
   writing only what differs. For anything past a few features, send it
   from Python rather than one CLI command per feature:

   ```python
   import json, ryucad
   spec = json.load(open("housing.json"))
   with ryucad.connect(".") as cad:
       cad.ensure(spec["part"], spec["features"], params=spec["params"])
       print(cad.call("mass", of="housing")["volume"]["value"])
   ```

   or `ryucad part ensure housing --from housing.json`. Several parts go as
   one `batch` of `part.ensure` ops (`cad.batch([ryucad.op("part.ensure", ...), ...])`),
   one change in the activity log and one `undo`.
4. **Check against your numbers.** `ryucad mass <part>` gives the volume,
   `ryucad check` must say `passed`, and `ryucad holes <part>` lists every
   hole with its spec (`DIA 9 THRU, CBORE 15 5 DEEP`). If a volume is off,
   ensure the list up to each feature in turn and compare with your stages.
5. **Look.** `ryucad render <part> --no-sketches --out part.png`, then read
   the PNG.
6. **Edit by parameters.** Change `params` in the ensure and send it again,
   or `ryucad param set <part> "t=15 mm"`. Check again. `ryucad undo` takes
   back your latest change.

Sending the same ensure again writes nothing (`unchanged`), so keep the whole
part in one file or one Python structure and send all of it after every edit.

## Edges and faces for fillets, chamfers and holes

Fillets and chamfers name edges as `<part>/<solid>/<32 hex>`. The names are
deterministic (the same feature list gives the same names in any project)
but exist only after a build, and ryucad has no selection by geometry. So
build in stages:

1. Ensure the list up to the feature that needs the edges.
2. `inspect` the part and filter its edges by type, radius and position. The
   filter is in `reference.md`. `inspect` gives geometry in metres.
3. Put the names in the feature and ensure the whole list again.

The worked example was made that way: the four vertical edges of the flange
for `corners`, the four arcs of radius 30 mm at z = t for `junction`, and
the two circles at z = t + h for `top_ch`. Edges a feature makes take their
names from it, so if you change how a hole is placed, look up the edges of
its mouth again.

Prefer a sketch point to name where a hole starts: a sketch at the face
where the hole begins, its normal pointing out of the material. That needs
no edge names and avoids the traps of coaxial places.

## Traps

The ones that cost the most time. The full table, with what you see, is in
`reference.md`.

- A hole drills against its sketch's normal. A sketch on the bottom face at
  z = 0 (normal +z) drills downward, out of the part, removes nothing, and
  warns about nothing.
- A coaxial hole place (`--coaxial`) may drill the wrong way; pass
  `reverse` when you add it, because `feature edit --reverse` is refused.
- An empty `part.ensure` (`features: []`) deletes every feature of the part.
  `ryucad undo` brings them back.
- A parameter set to a bare number is a number, not a length: write
  `t=15 mm`, not `t=15`.
- A box's placement origin is its corner, not its centre.

## Worked example

`housing.json` is a flanged bearing housing: a 100 × 100 × t flange with
filleted corners, a boss of radius 30 and height h, four ribs, a counterbored
bore through it, a relief under it, four counterbored bolt holes and a
chamfer round the top. Ensure it into a new project, then:

- `ryucad mass housing` gives 170752.7767 mm³ (t = 12 mm, h = 40 mm).
- `ryucad param set housing "t=15 mm"` gives 197611.2725 mm³.
- `ryucad check` passes at both.

ryucad's tests build it to those numbers on every change.
