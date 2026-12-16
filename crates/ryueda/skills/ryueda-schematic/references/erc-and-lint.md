# ERC and lint: findings and how to fix them

**ERC** judges the electrical design: what is connected to what. **Lint** judges the drawn sheet: how readable it is. ERC errors fail `ryueda check`; lint findings are warnings with weights and a score, unless `lint configure` makes one an error.

```sh run=divider
ryueda erc
ryueda erc d
ryueda lint
ryueda lint --explain sch_crossings
```

Each ERC finding has an `id`, a `code`, a `severity`, a `message` and `refs` (the nets and pins involved, as `d:top/r1/2`).

## ERC findings

| Code | It means | Fix |
|---|---|---|
| `pin_conflict` | pins whose types can't share a net, such as two outputs | rewire, or correct a pin's type in its symbol (`symbol edit`) if the library is wrong |
| `power_undriven` | a net with power inputs and no power output, rail or power port | connect it to a rail (`connect PIN rail:3V3`), a regulator's output, or a power port |
| `pin_unconnected` | a pin on no net and not marked not connected | connect it, or `ryueda nc top/u1/5` if it is meant to float |
| `nc_connected` | a pin marked not connected is on a net | take it off (`disconnect`), or connect it on purpose by removing the mark (connect it again) |
| `net_single_pin` | a net with one pin | connect the other end, or remove the net |
| `input_undriven` | a net of input pins only: nothing drives it | connect an output, a rail or a pull resistor |
| `refdes_duplicate` | two parts share a designator | `ryueda annotate --reset all`, or give one `--refdes` (`component edit`) |
| `refdes_missing` | a placeholder designator (`R?`) | `ryueda annotate` numbers them |
| `footprint_missing` | a component names a footprint its library component doesn't list | `component edit --footprint` with one `libcomp show` lists |
| `pin_without_pad` | a symbol pin maps to no pad of the footprint | fix the library component's pin map (`libcomp edit --footprints`) |
| `pin_not_found` | a reference to a pin the symbol doesn't have | use a pin the symbol has (`symbol show`) |
| `pair_unmatched` | a differential pair whose halves don't point at each other, or both of one polarity | `net edit top/usb_p --pair-with usb_n --polarity p` (the other half takes the other polarity) |
| `intent_conflict` | a net joins different voltages, or a pair's halves carry different impedances | split the net, or correct the rails' or nets' intent |
| `library_fault` | a placed part fails its library's checks | fix it in the library (see `ryueda-parts`) |
| `part_unidentified` | a part with no maker part number | `libcomp edit … --mpn … --manufacturer …`, or `--from lcsc:C…` |
| `part_unsourced` | no supplier offers the part | add an offer (`--offer LCSC=C…`) or an alternate |
| `parameter_invalid` | a parameter that doesn't read (`4k7`) | write it with its unit: `--param "resistance=4.7 kOhm"` (a component's `--value` is free text, `4k7` is fine there) |
| `waiver_unused` | a waiver for a finding no design has any more | remove it: `ryueda erc waive <ID> --remove` |

## Accepting a finding

When a finding is right but intended, waive it with a reason. The reason is what a reviewer reads:

```text
ryueda erc waive <finding ID> --reason "J1 pin 5 is a mounting tab"
ryueda erc waive <finding ID> --remove
ryueda erc configure --severity pin_unconnected=error
```

`erc configure --severity CODE=error|warning|off|default` changes a code's severity for this project (`erc.json`).

## Lint

`ryueda lint` lists every rule with its weight, what it finds, why, and how to fix it. Most fixes are place instructions (see [place instructions](place-instructions.md)), and the lint's own `fix` text names them. The findings for a sheet are in `ryueda describe`, with its score.

```text
ryueda lint --explain sch_floating
ryueda lint configure --weight sch_crossings=4 --severity sch_density=off --prefer local_nets=labels
```

The weights score the drawn sheet. They don't steer the layout: use place instructions for that.
