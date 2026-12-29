# Units and reading answers

- **Input.** Quantities are strings with units (`"10 mm"`, `"0.5 in"`,
  `"90 deg"`), or bare numbers in the project's unit (`ryucad init --unit mm`).
  Expressions over parameters work wherever a quantity does: `"w / 2"`.
- **Output.** Every length an answer gives is in metres and in the
  project's unit: `<k>_m` beside `<k>` (`"12 mm"`), `m` beside `value`, and
  a plain key in metres (`radius`, `point`, `bounds.min`) beside
  `<k>_value`. A point's text is `"(20 mm, 20 mm, 12 mm)"`. Read the unit's
  text; compute with the metres.
- **The envelope.** Every command prints `{"ok": true, "result": …,
  "warnings": […]}` or `{"ok": false, "error": {"code", "message",
  "details"}}`.
- **Features that fail.** A write is kept even when a feature then doesn't
  build, and `inspect`, `sheet`, `render` and `mass` answer with the last
  shape that built. All of them say so in `warnings`: one `feature_failed`
  for each feature that fails for its own reason, with `dependents.count`
  for how many more fail only because of it, and `part_failed` for a part
  that can't be read. So the number failing is the warnings plus their
  counts; `ryucad rebuild <part>` lists every one. Don't trust a volume or a
  picture that comes with one.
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
