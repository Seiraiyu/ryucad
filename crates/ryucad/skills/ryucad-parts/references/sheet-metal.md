# Sheet metal

A base flange founds a sheet-metal solid from a sketch, and edge flanges bend
up from its straight edges. `ryucad feature add --help` covers `base_flange`,
`edge_flange`, `unfold` and `refold`. `ryucad flat <part>` gives the flat
pattern. When a feature of the solid fails, `flat` and the DXF export answer
`export_failed` and name it in `failing`: fix it before the sheet is cut.

```sh run=empty
ryucad init --unit mm
ryucad part create tab
ryucad feature add tab sketch --id outline --plane xy
ryucad sketch edit tab outline '[{"op": "add", "type": "point", "id": "a", "at": [0, 0]}, {"op": "add", "type": "point", "id": "b", "at": [50, 0]}, {"op": "add", "type": "point", "id": "c", "at": [50, 30]}, {"op": "add", "type": "point", "id": "d", "at": [0, 30]}, {"op": "add", "type": "line", "start": "a", "end": "b"}, {"op": "add", "type": "line", "start": "b", "end": "c"}, {"op": "add", "type": "line", "start": "c", "end": "d"}, {"op": "add", "type": "line", "start": "d", "end": "a"}]'
ryucad feature add tab base_flange --id sheet --sketch outline --thickness 1.5 --radius 1.5 --k-factor 0.44
ryucad rebuild tab
ryucad inspect tab
```

Then add an `edge_flange` with `--edge` set to one of the long edges `inspect`
lists, `--angle 90`, and `--length 15`.

A bead's square or ramp end right after an arc in its path is led out: the
path runs on straight along the arc's tangent first, by the sheet's
thickness, and a ramp's run back besides. The answer warns
`bead_end_led_out` with `end` and `length`. To keep the bead within the
drawn path, end the path in a line.
