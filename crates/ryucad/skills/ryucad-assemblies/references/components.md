# Bought parts from a catalogue

```sh run=empty
ryucad init --unit mm
ryucad components families
ryucad part create --assembly frame
```

```sh run=empty expect-error=invalid_param
ryucad components place EDLA-S1-M3-L8 --into frame --dry-run
```

- `components families` lists each family's dimensions. ryucad generates
  the solid; components.json gives the numbers a part number doesn't.
- `components sync` is the only command that reaches a supplier's site
  (JLCMC). It fetches the series ryucad decodes (EDLA, EDLG, EDLJ, TPAA,
  EMJM, HGYG) into this machine's cache, one page at a time, about 40 s.
  Add `--series CODE` for any other series.
- `components search` reads only the cache: `--family rubber_mount`,
  `--thread M3`, `--length 8mm`, or conditions like `length>=8mm` or a page's
  own parameter (`"Rubber Hardness=Shore A60"`). Each hit has its price
  (`price.breaks`, `price.currency`), its page and its datasheet.
- `components show MPN` gives one part: what its number says, its price,
  and `missing`, the dimensions components.json must still give, with
  `entry`, the JSON to add.
- `components place MPN --into ASM` places a decoded part number with no
  other flags once components.json has its entry. Without one it fails
  `invalid_param` (`needs_component_data`), as above, with the entry and
  the datasheet's address.
- `bom ASM --flat --prices` prices component lines from the cache, with a
  total by currency. A line without a price says why (`price_missing`).
- `bom ASM --prices --out ASM.xlsx` (or `--format xlsx --out FILE`) writes a
  workbook: `Indented` (folded by level), `Flat` (a total line per
  currency) and, when some line is JLCMC's, `JLCMC`, one line per part
  number in the columns of JLCMC's own BOM template, ready for its Upload
  BOM. Both views are always there, so `--flat` is refused. It is written
  offline from the cache.
- A `components_cache_stale` warning names the sync to run. The project
  never needs the cache: a deleted cache rebuilds the same.
