# Units and reading answers

- **Input.** Quantities are strings with units (`"10 mm"`, `"0.5 in"`,
  `"90 deg"`), or bare numbers in the project's unit (`ryucad init --unit mm`).
  Expressions over parameters work wherever a quantity does: `"w / 2"`.
- **Output.** Lengths come back as `{"value": "10 mm", "m": 0.01}`: `value`
  as written, `m` in metres. `inspect`, `holes` and `mass` report geometry in
  metres (`bounds`, `origin`, `radius`), whatever the project's unit (#1637).
  Multiply by 1000 for millimetres.
- **The envelope.** Every command prints `{"ok": true, "result": …,
  "warnings": […]}` or `{"ok": false, "error": {"code", "message",
  "details"}}`.
- **Exit codes.** 0 worked; 1 you can fix it (the error says how); 2 bad
  arguments; 3 no usable project (run `ryucad init`, or `-C <dir>`); 4 not
  your fault (a crash or the disk).
- **Revisions.** Every write answers the part's `revision`. Pass it as
  `--expect` on the next write to refuse it if anyone changed the part since.
- **Names.** Faces and edges have stable names (`plate/base/0b67429e…`):
  `<part>/<solid>/<name>`, where the solid is named by the feature that
  founded it. Names survive edits to sizes and parameters, so a script can
  keep them.

```sh run=empty
ryucad init --unit mm
ryucad part create plate
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad inspect plate --entity 0b67429ea62a4b49444e0870612f44a1
```
