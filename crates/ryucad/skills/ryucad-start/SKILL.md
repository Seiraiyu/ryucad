---
name: ryucad-start
description: "Use when asked to model, design or change a mechanical part, bracket, enclosure, housing or assembly as CAD, when a folder holds a ryucad.json, or when ryucad is installed and the task is 3D geometry. Start here: the workflow, the CLI or the Python client, units and answers, and where each recipe is."
---

# ryucad: start here

ryucad {{version}} is CAD you drive from the command line. A model is a folder of
JSON feature files in Git, rebuilt exactly the same way every time. Every
command prints one JSON document and exits 0 when it worked.

## 1. Check what is installed

```sh
ryucad version
```

For scripts, the Python client at the same version (see `ryucad docs python`):

```bash
pip install ryucad=={{pip_version}}
python -c "import ryucad; print(ryucad.__version__)"
```

## 2. Choose the CLI or the Python client

- **One or two edits, or reading a model:** the CLI, as below.
- **Building a part of more than a few features, or several parts:** the
  Python client. Write the whole part as one `part.ensure` and send it in one
  `batch`. It writes only what changed, is one undo step, and rebuilds once.
  Read `ryucad docs python` before you start.
- Any CLI command prints the op it would send with `--print-request`; paste
  that into a batch.

## 3. Make a project

```sh run=empty
ryucad init --unit mm
ryucad part create plate
```

`init` writes `ryucad.json` and an AGENTS.md. Bare numbers take the project's
unit (`mm` here). Answers give every length in metres and in that unit
beside it (`"m"` and `"value"`, `radius_m` and `radius`, `radius` and
`radius_value`): read the unit's text. A pose (`origin_m`, `z`, `x`)
is as an instance file holds it, so it can be copied into one.

## 4. The loop

Build in small steps, and look after each one:

```sh run=empty
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad rebuild plate
ryucad check plate
ryucad render plate --out plate.png
```

1. **Inspect** what is there: `ryucad feature list plate`, `ryucad inspect plate`.
2. **Write**: `feature add`, `feature edit`, `param set`, or one `batch`.
3. **Read the answer**: `ok`, the feature's `ok` in `rebuild`, any `warnings`.
   A write that is accepted can still fail to build. `feature add` and
   `feature edit` then warn that the feature written fails, and why, and the
   same for any other they broke; a `batch` warns once, at its end. After
   other writes, `rebuild` says so.
   Each `add` and `edit` waits for the part's rebuild, so make several edits to
   a heavy part as one `batch`, which rebuilds once.
4. **Check**: `ryucad check plate` exits 1 if anything fails.
5. **Look**: `render` and open the PNG. It leaves out the sketches features
   consume; `--sketches` draws them too, `--no-sketches` none. `--xray`
   shows what is inside (`ryucad docs start/loop`).
6. **Edit** a parameter or a feature and go round again.

**Showing the person something.** `ryucad focus <part>` opens a part or
assembly in their window, and `ryucad focus --project` the whole project. When
they ask for "the top assembly", use `--project`, or a name from the answer's
`tops`; `top` says whether what is open is one. Tell them the name in the
answer, not the one you meant.

Before you say a part is done, `check` passes and you have looked at a render
from more than one `--view` (`iso`, `top`, `front`).

## 5. Undo, try first, and guard

```sh run=empty
ryucad feature edit plate base --param z=10 --dry-run
ryucad feature edit plate base --param z=10
ryucad undo
```

- `--dry-run` answers what a write would do and writes nothing.
- `undo` takes back your latest change. A batch is one change.
- `--expect <revision>` refuses a write when someone else changed the part
  since you read its `revision`.

## Where next

| To | Read |
|---|---|
| Build a part: sketches, holes, patterns, fillets, shells | `ryucad docs parts` |
| Script a build in Python | `ryucad docs python` |
| Put parts together, check interference, a BOM | `ryucad docs assemblies` |
| Export STEP/STL/3MF, drawings, releases, Git | `ryucad docs deliver` |
| The loop worked through, with a hole and a fillet | `references/loop.md` (`ryucad docs loop`) |
| Units and reading answers | `references/units-and-answers.md` (`ryucad docs units-and-answers`) |
| An error code and its fix | `references/errors.md` (`ryucad docs start/errors`) |
| Known pitfalls of this version | `references/pitfalls.md` (`ryucad docs pitfalls`) |

Every command's `--help` ends with the guide for it.
