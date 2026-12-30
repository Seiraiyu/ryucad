# Manufacturing packages

A package is what JLCCNC's or JLC3DP's upload page takes: the part's files and
a summary to quote from. Nothing talks to JLC; you upload the zip.

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id b --param x=30 --param y=30 --param z=20
ryucad props set housing number=300-0001
ryucad manufacture set housing --process print --material PLA --colour white
ryucad manufacture package housing --for jlc3dp --quantity 5
```

| Service | Process | Files |
|---|---|---|
| `jlccnc` | `cnc` | `<number>.step` (AP214, mm), `drawings/<d>.pdf` |
| `jlccnc` | `sheet_metal` | those and `<number>-flat.dxf` (mm, bend notes) |
| `jlc3dp` | `print` | `<number>.step`, `<number>.stl` (binary) |

- `manufacture set <part>` writes `parts/<part>/manufacture.json`: `--process`,
  `--method` (`milled` or `turned` for `cnc`, `powder` or `filament` for
  `print`; change it with the process), `--material` (the shop's words; the PDM material when left out), `--finish`,
  `--colour`, `--note`. `""` clears one. It counts in the part's content hash,
  so a released part that gains it reads modified.
- The process is `--process`, else the file's, else `sheet_metal` for a part
  `ryucad sheet` reads as a bent sheet, else the service's first. A flat
  plate (no bends) defaults to `cnc`; give `--process sheet_metal` to have
  it laser cut.
- `--rev A` packages the official release A; without it, the working files
  (`manufacture_unreleased`).
- `--in <asm>` lists the press-in hardware seated in the part's holes there,
  by MPN, through the joints (`ryucad fasteners list`).
- The bought hardware is ordered from JLCMC with the BOM's workbook:
  `ryucad bom <asm> --prices --out <asm>.xlsx` has a `JLCMC` sheet for its
  Upload BOM (`ryucad docs components`).
- `summary.json` and `summary.txt` give the service, process, quantity,
  number, revision, material, finish, box, volume and mass (`ryucad mass`),
  a sheet's thickness, bends and flat, and the threads and fits by spec.
- The zip is `<number>-<rev>-<service>.zip` here, or `--out FILE.zip`, or
  `--out DIR/` for the files themselves (never inside the project).

| Code | What to do |
|---|---|
| `manufacture_needs_drawing` | A CNC part with tapped or fitted holes: `ryucad drawing create <part> d --views standard` |
| `manufacture_no_material` | `ryucad manufacture set <part> --material <TEXT>`, or `ryucad props set <part> material=<NAME>` |
| `manufacture_unreleased` | Order a release: `--rev <label>` |
| `manufacture_inserts_differ` | Occurrences carry different hardware; the first's is listed |
| `mass_uncertain` | Refused: ryucad can't vouch for the part's volume and mass (`ryucad mass <part>` shows the bound), and a shop would quote from them |
| `manufacture_not_sheet` | `ryucad sheet` reads no sheet at all: package it as `--process cnc`, or make it sheet metal |
