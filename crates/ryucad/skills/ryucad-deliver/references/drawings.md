# Drawings

```sh run=empty
ryucad init --unit mm
ryucad part create plate
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad drawing create plate plate-dwg --views standard
ryucad drawing lint plate plate-dwg
ryucad drawing export plate plate-dwg --out plate.pdf
ryucad drawing render plate plate-dwg --out plate-dwg.png
```

- `--views standard` lays out front, top, right and an isometric.
- `drawing lint` lists findings, each with the op that fixes it. Send the
  fixes with `drawing edit`.
- `drawing describe` says in words what each sheet shows, so you can check a
  drawing without an image.
- `drawing dim`, `note` and `gdt` add annotations. `drawing edit --help`
  lists the ops.
