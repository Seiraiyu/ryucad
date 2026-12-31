# Fabrication drawings: board documents

A board document is a drawing of the board for the fab: sheets with the board's outline, its holes by drill mark, dimensions, a datum, a drill table, the stackup, controlled impedance, the files the fab gets, and the fab notes. ryueda lays it out and draws it from the board every time, so it never goes stale. You make it, fill its fields, check it and export it.

```sh run=divider
ryueda board document create main --type fabrication
ryueda board document show main fab
ryueda board document describe main fab
```

`create` writes `boards/<board>/documents/fab.json`, laid out: `--size ansi_b|ansi_c|iso_a3|…`, `--standard asme|iso`, `--orientation portrait`. `show` answers the file, every table's rows, each view's scale and place, `missing_fields` (what the notes need) and `findings` (what didn't draw).

`show --items` adds each sheet's drawn items and, for each view and annotation, the items it owns and where it stands (`placed`: `at_mm`, a dimension's `offset_mm` and `normal`). The window paints and drags from it; an agent rarely needs it.

## Fill the notes' fields

```sh run=divider
ryueda board document edit main fab --ops '[{"op":"set","fields":{"fields":{"finish":"ENIG","class":"2","material":"FR-4 TG150","mask_colour":"GREEN","silk_colour":"WHITE"}}}]'
```

A field with no value prints `{finish}?` in orange on the sheet. `missing_fields` empty is done.

A note made from a template (`fab-notes`, `assembly-notes`) holds no text of its own: `show` gives its `template` and prints its lines. To change one line, set it by its number, counted from 1 as the sheet prints them (`NOTES:` is line 1); `"text": null` takes the line out. The other lines and their fields stay, and the note then keeps its own text instead of following the template, which the answer's `notices` says.

```sh run=divider
ryueda board document edit main fab --ops '[{"op":"set","id":"n1","line":6,"text":"5. BREAK ALL SHARP EDGES 0.3 MAX."}]'
```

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
- **A dimension's text and tolerance.** `set` a dimension's `text` (with `<>` once, where its value goes: `"<> TYP"`), its `tolerance` (`{"symmetric":"0.1mm"}`, `{"deviation":["0.1mm","-0.05mm"]}`, `"basic"` for a linear one, `"reference"`) and its `precision`; `null` clears each.

## Look, then export

```sh run=divider
ryueda board document render main fab --out fab.png
ryueda board document export main fab --out fab.pdf
ryueda board document export main fab --out fab.dxf
```

Open the PNG. A crossed box is a view that couldn't be drawn: `show`'s `findings` say why.

## Assembly documents

`ryueda board document create main --type assembly` makes the top view (and the bottom view when parts are placed there), the BOM and DNP tables and the assembly notes, laid out. An assembly view draws each part's fab outline (its courtyard where the footprint has none), its designator, pin 1 (a dot), polarity (a cathode bar or a `+`) and DNP parts crossed. Pin 1 and polarity are inferred from pin names (`1`; `K`, `CATHODE`, `-`, `NEG`; `+`, `ANODE`, `POS`, whole and in any case) and drawn only when exactly one pin matches. Hide or show classes per view:

```sh
ryueda board document edit main asm --ops '[{"op":"set","id":"v1","fields":{"values":true,"designators":false}}]'
```

A view can also draw named layers in line form: `"content": {"layers": ["silk.top", "fab.top"]}`.

## The lint

`ryueda board document lint main [D]` answers each document's findings and each sheet's score (100 less the findings' points). Each finding's `details.fixes` holds op batches: pass one to `board document edit … --ops` to fix it. `--explain CODE` explains a rule. `dwg_part_number_missing` names every fitted part the BOM table prints with no part number, in one finding with no fix: give the library component its number. Weights and severities are `lint.json`'s (`ryueda lint configure --severity dwg_field_missing=error`). `check` counts the same findings in its `documents` section.

## In packages

`ryueda board export main --out fab` writes `<board>-<document>.pdf` for each document (function `drawing`, with its `document` and `type`, in the manifest), and `--no-documents` leaves them out. Release packages put fabrication documents in `fab/` and assembly documents in `assembly/<board>/`; custom ones in neither.
