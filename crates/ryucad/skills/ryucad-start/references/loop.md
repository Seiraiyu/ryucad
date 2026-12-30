# The loop, worked through

A plate with a hole through its top face and a rounded edge. Each step is
followed by a look at the answer.

```sh run=empty
ryucad init --unit mm
ryucad part create plate
ryucad feature add plate box --id base --param x=60 --param y=40 --param z=8
ryucad rebuild plate
```

Find the top face and an edge by name. `inspect` lists every face and edge
with its geometry (in metres, and in the unit as `<k>_value`) and a stable `name`, which survives edits to
sizes:

```sh run=empty
ryucad inspect plate
```

The top face is the plane whose `frame.z` is `[0, 0, 1]`, at `origin` z =
0.008. Sketch on it and drill at a point:

```sh run=empty
ryucad feature add plate sketch --id top --face plate/base/0b67429ea62a4b49444e0870612f44a1 --face-origin ""
ryucad sketch edit plate top '[{"op": "add", "type": "point", "id": "p1", "at": ["30 mm", "20 mm"]}]'
ryucad feature add plate hole --id h1 --sketch top --diameter 6.6 --depth through_all
ryucad rebuild plate
ryucad check plate
ryucad render plate --view top --out plate-top.png
```

A hole drills into the face its sketch is on. `--face-origin ""` puts the
sketch's origin at the part's origin, projected, so `at` is in part
coordinates.

Then round a vertical edge (`curve.dir` `[0, 0, 1]`), named from `inspect`:

```sh run=empty
ryucad feature add plate fillet --id round --radius 3 --edge plate/base/b7df529dd9ca2f25ed751637a0dfa742
ryucad rebuild plate
ryucad mass plate
```

`mass` gives volume, area and centre: a quick check that the hole and fillet
took material away.

## Looking inside

A plain render shows only the outside. To see the hole through the plate:

```sh run=empty
ryucad render plate --xray --out plate-inside.png
```

- `--xray` draws everything as glass with its lines showing, those inside
  fainter. A part that `--highlight <ref>` points at stays solid, which is
  how to find one part in an assembly.
- `--see-through <ref>` (repeatable) makes only that part, instance or solid
  glass, such as a case around the rest.
- Cutting the model open is `--section`.

The person's window has the same: `ryucad xray on` and
`ryucad see-through <ref>` change what they see, not the project. Turn them
off when you are done: `ryucad xray off`, `ryucad see-through --all-solid`.
In X-ray their click takes the nearest part inside the one in front; clicking
again in the same place takes the next one behind it.

Your render never follows the window's X-ray. When the window has it and you
didn't ask for it, the answer warns `render_window_xray`.
