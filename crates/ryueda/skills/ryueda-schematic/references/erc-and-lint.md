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

## Correctness rules

Twelve built-in `sch_*` rules judge the schematic's electrical correctness while it is drawn. Their findings are in `ryueda lint`, `describe` (they cost the sheet's score) and `check` (all but `sch_part_sourcing`). DNP and footprint-only parts are never their subject.

| Code | Default | Finds |
| --- | --- | --- |
| `sch_input_floating` | error | an input on no net, or on a net nothing drives |
| `sch_decoupling_missing` | warning | a part's supply pins short of bypass capacitors (its `decoupling` parameter, else one per supply pin) |
| `sch_pull_missing` | warning | an open-drain output, or a reset, enable or boot pin, with no pull to a rail |
| `sch_level_mismatch` | warning | an input whose high threshold the driving level doesn't clear by ten percent |
| `sch_input_overvoltage` | error | a net more than 0.3 V over a pin's limit (its `tolerant`, else its domain) |
| `sch_cap_rating` | warning | a capacitor rated under 1.5 times the voltage across it |
| `sch_resistor_power` | warning | a resistor between two rails dissipating over half its rating |
| `sch_regulator_input` | error | a regulator's input above its `max_input_voltage` |
| `sch_connector_unprotected` | warning | a USB or `external` connector's signal with no TVS, diode or series part |
| `sch_testpoint_missing` | off | a rail, reset or debug net with no test point |
| `sch_name_convention` | warning | a name not in `standards.json`'s `naming` or `active_low` form |
| `sch_part_sourcing` | warning | a single-source part, or one the parts cache says is out of stock or at end of life |

They read a library component's per-pin I/O data: give a pin its domain, limits and role, then explain a rule or turn one on.

```text
ryueda libcomp edit rp2040_rp2040 --pin-data GPIO0=domain:IOVDD,tolerant:3.63V
ryueda lint configure --severity sch_testpoint_missing=warning
ryueda lint --explain sch_level_mismatch
```

