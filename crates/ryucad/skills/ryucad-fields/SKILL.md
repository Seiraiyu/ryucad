---
name: ryucad-fields
description: "Use when a part needs what B-rep can't hold: a gyroid or other TPMS infill, a lattice inside a shelled body, a conformal skin, or a body made from distances to another. Field bodies in ryucad: the field feature, its node tree, the template flags, distance nodes from solids and faces, and STL and 3MF exports beside the part's solids."
---

# Field bodies

A field body is a shape defined by a function (negative inside), sampled
by ryufield at the feature's resolution. It sits beside a part's solids:
it reads them (a `distance` node) but never changes them. Use one for an
infill, a lattice or a skin; keep every mounting face, bore and mate on
B-rep solids.

The common case is one command: a TPMS inside a solid, set in by half
its skin, kept off other solids.

```sh run=empty
ryucad init --unit mm
ryucad part create bracket
ryucad feature add bracket box --id bracket --param x=60 --param y=40 --param z=20
ryucad feature add bracket cylinder --id bosses --radius 4 --param height=20 --origin 8,8,0
ryucad feature add bracket field --id infill --tpms gyroid --cell 8mm --thickness 0.6mm --fill bracket --skin 1.2mm --keep-out bosses --clearance 2mm --resolution 1mm
ryucad feature add bracket shell --id skin --target bracket --thickness 1.2mm
ryucad feature add bracket boolean --id mount --op unite --target bracket --tool bosses
ryucad rebuild bracket
ryucad export bracket --out bracket.3mf --chord 0.1mm
```

The flags write an ordinary tree (`ryucad feature show bracket infill`),
which `feature edit --node` then changes as JSON. Order matters: the field
reads `bracket` and `bosses` where it stands, so it comes before the shell
hollows the bracket and before the bosses are joined. More bosses join
`bosses` first (`--operation join --target bosses`), so one keep-out
holds them all.

- **Resolution** is the field's cell: 0.2 mm for a print, 1 mm while you
  iterate. Time and memory grow as the cube of 1/resolution.
- **Exports**: STL and 3MF write the field body as one more mesh beside the
  part's solids (3MF: one object of components, which readers unite), and
  warn `export_overlapping_bodies` where they overlap, which the skin's
  offset makes on purpose. STEP, USD and DXF refuse a field body
  (`export_field_unsupported`).
- **`field_unresolved`**: corners the octree couldn't decide; the volume's
  bound counts them. Usually a face exactly on a cell corner: change the
  resolution slightly.
- **Distances** are measured to the body's mesh at the node's `chord`
  (0.01 mm by default), signed for a solid, `"side": "unsigned"` for faces.
  A field body can't be measured to: reuse its tree with a `field` node
  instead.
- **The display mesh** (`mesh.get`, renders, mass) is the raw sampled mesh;
  an export simplifies it to its chord.
- Interference and clearance checks don't take field bodies yet.

The nodes and their fields: `references/nodes.md` (`ryucad docs fields/nodes`), and
`ryucad feature types field`.
