# Fabrication drawings: board documents

A board document is a drawing of the board for the fab: sheets with the board's outline, its holes by drill mark, dimensions, a datum, a drill table, the stackup, controlled impedance, the files the fab gets, and the fab notes. ryueda lays it out and draws it from the board every time, so it never goes stale. You make it, fill its fields, check it and export it.

```sh run=divider
ryueda board document create main --type fabrication
ryueda board document show main fab
ryueda board document describe main fab
```

`create` writes `boards/<board>/documents/fab.json`, laid out: `--size ansi_b|ansi_c|iso_a3|…`, `--standard asme|iso`, `--orientation portrait`. `show` answers the file, every table's rows, each view's scale and place, `missing_fields` (what the notes need) and `findings` (what didn't draw).

## Fill the notes' fields

```sh run=divider
ryueda board document edit main fab --ops '[{"op":"set","fields":{"fields":{"finish":"ENIG","class":"2","material":"FR-4 TG150","mask_colour":"GREEN","silk_colour":"WHITE"}}}]'
```

A field with no value prints `{finish}?` in orange on the sheet. `missing_fields` empty is done.

## Edit by ops

`edit --ops` takes a list, all or nothing: `add` (`kind`: sheet, view or annotation, and its `value`), `remove` (`id`), `set` (`id`, or none for the document, and `fields`; `null` clears one) and `move` (`id`, and `at` or `offset`). Shortcuts add one annotation each:

```sh run=divider
ryueda board document dim add main fab --type linear --view v1 --a outline/e1 --b outline/e3
ryueda board document note add main fab --text "BOARD THICKNESS 1.6 MM"
ryueda board document layout main fab --dry-run
ryueda board document layout main fab
```

- **Places.** On a sheet, `at` is from its lower left corner in millimetres; on a view, a dimension's `at` is from the view's centre. `layout` chooses whatever has no place and writes it back; `layout` again chooses everything afresh.
- **References** name the board: `outline` (with `--extent x|y` for the overall size), `outline/e<k>`, `cutout/c<k>`, `hole/<id>`, `via/<id>`, `pad/<ref>/<n>`, `part/<ref>`, `datum/g1`. Counting starts at 1. One that isn't on the board is refused with `candidates`.

## Look, then export

```sh run=divider
ryueda board document render main fab --out fab.png
ryueda board document export main fab --out fab.pdf
ryueda board document export main fab --out fab.dxf
```

Open the PNG. A crossed box is a view that couldn't be drawn: `show`'s `findings` say why.
