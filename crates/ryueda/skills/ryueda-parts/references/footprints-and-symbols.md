# Footprints and symbols: drawing them by ops

Both are made and changed by `--ops`, a JSON list of operations. Put long lists in a file and pass `--ops @ops.json`, or `-` to read stdin.

## A footprint

```sh run=divider
ryueda footprint create Test_Pad --mount smd --ops '[{"op":"add","pad":null,"number":"1","kind":"smd","shape":"rect","at":[0,0],"size":["1","1"],"layers":["copper.top","mask.top"]},{"op":"add","graphic":null,"type":"rect","layer":"courtyard.top","start":["-1","1"],"end":["1","-1"],"width":"0.05"},{"op":"add","field":"reference","layer":"silk.top","at":[0,"1.5"],"size":["1","1"],"thickness":"0.15"}]'
ryueda footprint render test_pad --out fp.svg
ryueda footprint scene test_pad
ryueda lib check --footprint test_pad
ryueda footprint show test_pad
ryueda footprint delete test_pad
```

- **Pads.** `{"op":"add","pad":null, "number", "kind", "shape", "at", "size", "layers"}`. `kind` is `smd`, `through`, `connector` or `npth`. A `through` or `npth` pad takes a `drill`, written with its shape: `"drill":{"shape":"round","diameter":"3"}` (left out, it is refused at `/ops/0/drill/shape`).
- **Graphics and fields.** Lines, rectangles, circles and arcs on `courtyard.*`, `silk.*` and `fab.*` (`{"op":"add","graphic":null,"type":"rect",…}`), and the `reference` and `value` fields.
- **Edits.** `footprint edit <id> --ops '[…]'` takes `add`, `remove`, `set` and `move` ops. An existing pad is named by its ID (`p1`, as `footprint show` lists under `pads`), not by its number: `[{"op":"set","pad":"p1","size":["0.6","0.7"]}]`. An assembly correction, the quarter turn a fab's pick and place needs added (measured in its viewer, `ryueda-board`'s "Pick and place rotations"), is set by its form: `{"op":"set","assembly":"jlc","rotation":"270deg"}`, and `null` or `remove` drops it. The answer gives each board placing the footprint its DRC delta (`boards[].drc.added`). Try it with `--dry-run` first, which answers the same without writing.
- **Lengths.** Strings with a unit, or numbers in the project's unit. Coordinates are in the footprint's frame, from its origin.
- **Courtyard.** Draw it: placement and DRC space parts by it. `footprint show` gives the `courtyard` box and the `bbox` of the pads and of everything.
- **Looking at it.** `footprint render` draws it as SVG or PNG; `footprint scene` answers its shapes as `board scene` does a board's, with `facts`: `pads`, `courtyard` (whether it has one), `height_nm`, and each 3D model's `path` and `present` (`false`, with its `fault`, when the file is missing or isn't the one it was written against).

## A symbol

```sh run=divider
ryueda symbol create R_Small --ops '[{"op":"add","pin":"1","type":"passive","at":["0","3.81"],"side":"up","length":"1.27 mm"},{"op":"add","pin":"2","type":"passive","at":["0","-3.81"],"side":"down","length":"1.27 mm"},{"op":"add","graphic":"rect","start":["-1.016","2.54"],"end":["1.016","-2.54"]}]'
ryueda symbol show r_small
ryueda symbol render r_small --out sym.png
ryueda symbol scene r_small
ryueda lib check --symbol r_small
```

- **Pins.** `pin` (its number), `type` (`input`, `output`, `bidirectional`, `tri_state`, `passive`, `free`, `unspecified`, `power_in`, `power_out`, `open_collector`, `open_emitter`, `no_connect`), `at`, `side` (the way it points), `length`, and a `name`.
- **Units.** `symbol edit <id> --units N` splits a symbol into units, then give each pin its `unit`.
- **Grid.** Keep pins on the 50 mil grid (1.27 mm); the lint reports any that aren't.
- **Looking at it.** `symbol render <id> --out sym.svg|sym.png [--theme light|dark] [--scale N]` draws its units laid out on one sheet, cropped to what they draw, as `render` draws a sheet; `symbol scene` answers that sheet's items as `scene` does (each unit's owner `<id>/u<n>`).

## A symbol from a pin table

`libcomp create --from … --pins pins.csv` draws the symbol of a part KiCad has none for, from its datasheet's pins:

```csv pins
number,name,type,side
1,BOOT,output,right
2,VIN,power_in,left
3,EN,input,left
4,SS,input,left
5,VSENSE,input,left
6,COMP,output,right
7,GND,power_in,bottom
8,PH,output,right
```

- **`type`.** `input`, `output`, `bidirectional`, `passive`, `power_in`, `power_out`, `open_collector`, `no_connect`; short spellings such as `in`, `io` and `nc` are read too.
- **`side`, `group`, `unit`.** Optional. With no `side`, the project's standards place the pin by its type and name. A side you give is kept: where the standards would put it elsewhere, the answer's `findings` says so.

Where KiCad has a symbol under another name, take it with `--symbol kicad:<LIB>:<NAME>` instead: `--symbol kicad:Connector_Generic:Conn_01x02` for a two-pin header.

## Tying them together

A library component names its symbol and footprints, mapping pins to pads by number. To map them otherwise:

```text
ryueda libcomp edit my_part --footprints '[{"footprint": "sot23", "pins": {"1": ["3"], "2": ["1"], "3": ["2"]}}]'
```

## Lint findings

`lib check` lists footprint and symbol findings. Each footprint finding says what is wrong. Each symbol finding (`sym_pin_off_grid`, `sym_pin_side`, `sym_pin_inward`, `sym_pin_group`, `sym_pin_length`, `sym_shape`, `sym_body_margin`, `sym_units`) carries the `symbol edit` ops that fix it. `ryueda lint` explains each `sym_*` rule.
