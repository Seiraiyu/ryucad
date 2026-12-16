# ryucad reference: request shapes, edge filter and traps

Everything here was checked against the binary that ships this file. Where
a request shape is in doubt, ask ryucad:

- `ryucad feature types <type>` lists the fields a feature type takes.
- `ryucad activity --limit 1`, after any CLI command, shows the request it
  sent (`method` and `params`): the shape to put in a `part.ensure` or a
  batch.
- `ryucad part ensure --help` and `ryucad batch --help` give the file
  formats.

## part.ensure

```json
{"part": "housing",
 "params": {"t": "12 mm", "h": "40 mm"},
 "features": [{"id": "flange", "type": "box", ...}, ...]}
```

- `features` is the whole ordered list. A feature left out is deleted, and
  an empty list deletes them all.
- Each feature has an `id` and a `type`, then `feature.add`'s fields.
- A sketch carries its `sketch.edit` ops as `ops`.
- `params` is the whole parameters file. Leave it out to leave the file as
  it is.
- Quantities are strings holding expressions: `"100"` (millimetres),
  `"t"`, `"t + 30 mm"`.
- The answer says `created`, `updated`, `unchanged` or `deleted` for the part
  and for each feature, and carries the rebuild report.

## Feature shapes

These are the shapes the worked example uses.

| Feature | Shape |
|---|---|
| Box | `{"type": "box", "params": {"x": "100", "y": "100", "z": "t"}, "placement": {"origin": ["-50", "-50", "0"]}}`. The origin is the box's corner. |
| Cylinder | `{"type": "cylinder", "radius": "30", "params": {"height": "h"}, "placement": {"origin": ["0", "0", "t"]}, "operation": "join"}`. The origin is the centre of its base, and it rises along +z. `operation` is `join` or `cut`; leave it out for a new solid. |
| Sketch on a plane | `{"type": "sketch", "plane": "zx", "ops": [...]}`. The sketch's first coordinate runs along the plane name's first axis: on `zx`, `at: [u, v]` is z = u, x = v. |
| Sketch at a place | `{"type": "sketch", "placement": {"origin": ["0", "0", "t + h"]}, "ops": [...]}`. Parallel to xy, normal +z. A sketch takes one of `plane`, `placement` and `face`. |
| Sketch ops | `{"op": "add", "type": "point", "id": "p1", "at": ["t", "25"]}`, `{"op": "add", "type": "line", "id": "l1", "start": "p1", "end": "p2"}`, `{"op": "add", "type": "fix", "a": "p1"}`, `vertical` and `horizontal` (`a`), `distance_x`, `distance_y` (`a`, `b`, `value`) and `length` (`a`, `value`). |
| Extrude | `{"type": "extrude", "sketch": "rib_sk", "operation": "join", "extent": {"type": "symmetric", "length": "8"}}` |
| Circular pattern | `{"type": "pattern", "form": "circular", "features": ["rib"], "axis": "z", "count": "4", "angle": "360"}` |
| Fillet | `{"type": "fillet", "radius": "10", "edges": ["housing/flange/<hex>", ...]}` |
| Chamfer | `{"type": "chamfer", "d": "1", "edges": [...]}` |
| Hole at sketch points | `{"type": "hole", "sketch": "bolt_sk", "form": "counterbore", "diameter": "9", "counterbore": {"diameter": "15", "depth": "5"}, "depth": "through_all"}`. A blind depth is `{"blind": "5"}`. A hole at every point of the sketch. |

## Edge filter

`inspect` lists every body's faces, edges and vertices, with geometry in
metres. This keeps the edges that match, as references ready for a fillet or
chamfer. Sizes and heights are in millimetres.

```python
MM = 1e-3

def edges(model, curve=None, radius=None, z=None, along=None):
    """Edge references from `inspect`, filtered: curve 'line' or 'circle',
    radius in mm, z (mm) of both ends, along 'x', 'y' or 'z' for lines."""
    found = []
    for body in model["bodies"]:
        pts = {v["name"]: v["point"] for v in body["vertices"]}
        for e in body["edges"]:
            c = e["curve"]
            if curve and c["type"] != curve:
                continue
            if radius is not None and abs(c.get("radius", -1) - radius * MM) > 1e-9:
                continue
            if along is not None:
                i = "xyz".index(along)
                if c["type"] != "line" or abs(abs(c["dir"][i]) - 1) > 1e-9:
                    continue
            if z is not None:
                if any(abs(pts[v][2] - z * MM) > 1e-9 for v in (e["start"], e["end"])):
                    continue
            found.append(f'{model["part"]}/{body["solid"]}/{e["name"]}')
    return sorted(found)

m = cad.call("inspect", part="housing")
# The worked example (t = 12, h = 40), with the features before each ensured:
#   corners:  edges(m, along="z")                       (the flange's 4)
#   junction: edges(m, curve="circle", radius=30, z=12) (4 arcs by the ribs)
#   top_ch:   edges(m, curve="circle", z=52)            (the boss's 2 rims)
```

Faces work the same way: `body["faces"]` has `name`, `surface.type`
(`plane`, `cylinder`, ...), `surface.radius` and `surface.frame` (`origin`,
`z`). A face's outward normal is `frame.z`, turned round when `reversed` is
true.

## Traps

| Trap | What you see | What to do |
|---|---|---|
| A hole drills against its sketch's normal | A sketch on the bottom face (z = 0, normal +z) drills down, out of the part: the volume doesn't change and nothing warns. | Put the sketch where the hole starts, its normal out of the material, and check the volume. |
| A coaxial place may drill the wrong way (#1633) | `--coaxial <top circular edge>` on a 20 mm cylinder: a 10 mm blind hole removed the whole 20 mm length. With `--reverse` it removed 10 mm. | Pass `reverse: true` in the place when you add it, and check the volume. Better, use a sketch point. |
| `--face` with `--coaxial` is dropped (#1634) | `feature show` has no `face` in the place. No warning. | Don't rely on `--face` to pick the side. |
| A hole's `--reverse` can't be edited (#1635) | `feature edit <part> <hole> --reverse`: `invalid_param`, "a hole has no reverse". | Delete the hole and add it again, or change the place in the ensure and send it again. |
| No selection by geometry (#1636) | `inspect` lists every entity, named by hash. | Filter it (above). |
| `inspect` is in metres (#1637) | A 30 mm radius reads `0.03`. Answers of `feature add` give both `m` and `value`. | Multiply by 1000, or compare in metres. |
| Request shapes aren't the CLI's flags (#1638) | `--help` mentions `--json` help, which isn't there: `--json` is a usage error. | `ryucad activity --limit 1` after a CLI command, or `ryucad feature types <type>`. |
| An empty `part.ensure` deletes the part's features (#1639) | Every feature `deleted`. A script that read an empty list (an activity log after a daemon restart, say) wipes the part. | Never send an empty `features` list by accident. `ryucad undo` restores. |
| Parameter names are lowercase | `W="5 mm"`: `invalid_id`, "must be lowercase letters, digits and _". | `w`, `wall_t`. |
| A bare number is a number | `param set p t=15` where a length goes: `unit_mismatch`, "t is a number; a length goes here". | `"t=15 mm"`. In features, bare numbers are millimetres. |
| A box is placed from its corner | `origin: [0, 0, 0]` puts the box in +x, +y, +z. | Origin `[-x/2, -y/2, 0]` to centre it. |
| A sketch takes one placement | `--plane` with `--origin`: `usage`, "give a sketch one of a plane, a placement and a face". | A `placement` alone, for a plane parallel to xy at a height. |
| Renders draw sketches | Sketch points and lines over the model. | `render --no-sketches`. |
| Edge names come from the feature that made them | Changing how a hole is placed renamed its mouth's edges: a chamfer on them failed with `reference_unresolved`. | After changing a feature, look the edges after it up again. |
