---
name: ryueda-parts
description: Use when you need a part in ryueda - finding one by value, package or part number, making a library component by hand or from a catalogue record or datasheet, importing KiCad libraries, sharing a library between projects, or drawing a footprint or symbol and checking its courtyard and pads.
---

# Parts in ryueda

A **library component** (libcomp) is what a schematic places: a symbol, one or more footprints with pin-to-pad maps, a value, typed parameters, a maker and part number, and offers. It lives in this project's library (`lib/self/…`), or in a **library project** another project names with `lib add`.

The examples continue the divider from `ryueda-start`, whose library holds `myparts_r` and the footprint `myparts_r_0402`.

## Find a part

```sh run=divider
ryueda parts search resistor package=0402
ryueda parts search resistor 'resistance>=1 kOhm'
ryueda libcomp list
ryueda libcomp show myparts_r
```

Terms are a category first (`resistor`, `capacitor`, `ic`…), then conditions `name=value`, `name>=value`, `name<=value` or `name~text`. **Quote conditions with `>` or `<`**: the shell reads them otherwise. Typed values take units: `'capacitance>=100nF'`, `'resistance<=4.7 kOhm'`, `voltage_rating=16V`; a value as a BOM writes it, with no unit (`resistance=10k`, `3.3K`, `330`, `capacitance=4.7u`), is in the parameter's unit. `--in jlc` searches the JLC catalogue, after `ryueda parts sync jlc`. See [catalogues](references/catalogues.md).

## Make a part by hand

```sh run=divider
ryueda libcomp create "R 0402 4.7k" --id r_4k7 --symbol myparts_r --footprint myparts_r_0402 --prefix R --value 4.7k --category resistor --param "resistance=4.7 kOhm" --param package=0402 --mpn RC0402FR-074K7L --manufacturer Yageo --offer LCSC=C25900
ryueda libcomp show r_4k7
ryueda lib check
```

The footprint's pads map to the symbol's pins by number. Give `--footprints` JSON to map them otherwise (see [footprints and symbols](references/footprints-and-symbols.md)). Read the answer's `faults`: a parameter without its unit is `parameter_invalid`.

## Make a part from a catalogue record

```sh
ryueda parts sync jlc
ryueda libcomp create "100nF 0402" --from lcsc:C1525 --dry-run
ryueda libcomp create "100nF 0402" --from lcsc:C1525
```

`--from` takes the maker, part number, description, datasheet and category from the record. It never copies the record's parameters: it lists them under `from.parameters`, and you give those you want with `--param`. A record's datasheet is the distributor's link (JLC's, say); give the maker's own with `--maker-datasheet URL`, which `libcomp datasheet` prefers:

```sh
ryueda libcomp edit my_part --maker-datasheet https://www.ti.com/lit/ds/symlink/tps54331.pdf
ryueda libcomp datasheet my_part
ryueda libcomp datasheet buck/u1 --open
```

`libcomp datasheet` takes a library component or a placed component and answers `url` (the maker's, else the distributor's, else null) and `source` (`maker` or `distributor`); `--open` opens it in the browser. `libcomp show` and `component show` give both. With KiCad's libraries (an install, or `ryueda parts sync kicad`) it also makes the symbol, footprint and 3D model. The answer's `needs_review` lists what a person must still check against the datasheet. For a part KiCad has no symbol for, give `--pins pins.csv` from its datasheet ([an example](references/footprints-and-symbols.md)), or KiCad's symbol by name with `--symbol kicad:<LIB>:<NAME>`.

## Bring in a KiCad library

```sh
ryueda import kicad MyLib.kicad_sym MyLib.pretty MyLib.3dshapes --dry-run
ryueda import kicad MyLib.kicad_sym MyLib.pretty MyLib.3dshapes
```

Importing again updates what changed and deletes nothing. IDs are `<library>_<name>`, lowercase: `MyLib`'s `R_0402` becomes `mylib_r_0402`. A library shared between projects: [libraries](references/libraries.md).

## Check a footprint

```sh run=divider
ryueda footprint list
ryueda footprint show myparts_r_0402
ryueda footprint render myparts_r_0402 --out fp.svg
```

`footprint show` answers `courtyard` (`top` and `bottom`, each a `box` and `open`) and `bbox` (`pads`, `all`) in the footprint's own frame, in nanometres. Use them to space parts on a board. Drawing footprints and symbols by `--ops`: [footprints and symbols](references/footprints-and-symbols.md).
