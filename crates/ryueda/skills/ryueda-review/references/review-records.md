# Review records: findings against stable references

A review record (`review/<id>.json`, committed with the project) holds one reviewer's findings on a design. Each finding points at what it is about by references that survive edits.

```sh run=divider
ryueda review record add --id rv1
ryueda review record finding rv1 --code review_note --ref top/r1 --message "R1 could be 1%"
ryueda review record finding rv1 --code review_divider_ratio --severity error --ref top/r1 --ref top/r2 --message "OUT is 2.5 V; the ADC wants under 2 V"
ryueda review record show rv1
```

## References a finding takes

`--ref` (repeat it for several) must resolve, or the finding is refused:

```text
top/r1              <block>/<component>
top/r1/2            <block>/<component>/<pin>
top/out             <block>/<net>
d:r1   d:r1/2       a check finding's <design>:<path>[/<pin>]
main:R1  main:R1/2  a board part or pad, as board findings name it
main:track/<id>  main:via/<id>  main:pour/<id>
```

A finding whose references stop resolving (its part was deleted) is reported as `review_stale` by `check`.

## Codes and severity

| Code | For |
|---|---|
| `review_bus_pullup` | an I2C or similar bus without its pull-ups |
| `review_reset_floating` | a reset or enable pin left floating |
| `review_regulator_caps` | a regulator missing its input or output capacitors |
| `review_crystal_load` | a crystal's load capacitors wrong for it |
| `review_usb_c_cc` | USB-C CC pins without their resistors |
| `review_connector_esd` | a connector's lines without ESD protection |
| `review_unused_input` | an unused input left floating |
| `review_led_current` | an LED's current outside its rating |
| `review_divider_ratio` | a divider whose ratio doesn't give what is wanted |
| `review_checklist` | a finding from the project's own checklist |
| `review_note` | anything else |

`--severity warning` is the default. An open `error` fails `check`.

## Closing findings

```sh run=divider
ryueda review record add --id rv2
ryueda review record finding rv2 --code review_note --ref top/r2 --message "R2's footprint is 0402"
ryueda review record list
```

```text
ryueda review record resolve rv2 <finding ID> --reason "changed to 0603"   it was fixed
ryueda review record waive rv2 <finding ID> --reason "0402 is fine here"   accepted as it is
```

The finding ID is in the `finding` answer and in `record show`.

## Adopting a check's finding

A finding that `check`, `review checklist run` or `review brief` lists has an `id`. Record it by that ID instead of retyping it:

```text
ryueda review record finding rv1 --from <finding ID>                        ERC or a checklist's
ryueda review record finding rv1 --from <finding ID> --board main           DRC, SI or PI on a board
ryueda review record finding rv1 --from <finding ID> --severity error --message "..."
```

It takes the check's code, severity, references and message (`--severity` and `--message` override), and the record says where it came from (`from: {check, id}`, and `board` for a board's finding, which is then always read on that board). An ID no check reports now is refused with where to look. `--code` takes any check's code too (`erc_*`, `drc_*`, `si_*`, `pi_*`, `sim_measure`, `review_*`), so a finding you write yourself can be coded as the check would.

## Cleared on read

An adopted finding is read against what its check reports now. When the check stops reporting it, `record list` and `record show` mark it `cleared` (with `why`), `check` no longer counts it, and `review record resolve` without `--reason` resolves it with the reason `cleared`. A testbench's finding reads `sims_not_run` until its benches have been run or read from the cache.

## Editing a finding

```text
ryueda review record edit rv1 <finding ID> --severity error
ryueda review record edit rv1 <finding ID> --message "R1 wants 0.1%" --add-ref top/r2
ryueda review record edit rv1 <finding ID> --ref top/r1/1                  replaces its refs
```

The finding keeps its ID. Changing an adopted finding's code or references unlinks it: it is your own from then on, and no longer clears. `--dry-run` judges an edit without writing it, and `undo` takes it back.

## The verdict

```text
ryueda review record verdict rv1 ready --summary "fine to release"
ryueda review record verdict rv1 ready_with_changes --summary "after R1 is 1%"
ryueda review record verdict rv1 not_ready --summary "OUT is above the ADC's range"
```

A verdict is recorded at the design's revision then (review records themselves don't count), and given again it replaces the last. Once the design moves, it reads `stale: true`. The design's newest verdict is the one at the current revision, else the last given (`order`). If it is `not_ready`, it fails `check` (`review_not_ready`) and stops a release, until a new verdict replaces it.

## Distances on the board: `near`

A checklist check can require a part near each pin or part it selects:

```json
{"id": "iovdd", "message": "IOVDD has 100 nF within 8 mm by its loop",
 "select": {"refdes": "U3", "pin_name": "IOVDD"},
 "require": {"near": {"category": "capacitor", "min": "100nF", "max": "100nF",
                      "on": "same_net", "within_mm": "8", "by": "loop"}}}
```

- **`on`.** `same_net` looks among parts on the subject's net (a part's: any of its nets), `pin_net` among parts on any net of the subject's part, `any` among every part of the category.
- **`by`.** `edge` is the closest distance between the two parts' pads. `loop` is the decoupling loop through the copper, as PI measures it: from the pin along its net to the part's pad, then from the part's other pad to the nearest via on its net.
- **`within_mm`.** A positive length (`3`, `3mm`, `120mil`).

It needs a board: `review checklist run --board main`, `review brief --board main`, and `check` (each board's section). Without one it is skipped `no_board`; a part not on the board is skipped `unplaced`. A miss is `review_checklist` with `details.distance_mm`, `details.nearest` (the nearest part's reference, or null) and `details.within_mm`.

## Hosted review

On a GitHub pull request, `ryueda review status`, `review threads`, `review comment` and `review renders` talk to the hosted review service (they need a GitHub token: `RYUEDA_REVIEW_TOKEN`, `GH_TOKEN` or `gh`). `ryueda review --help` lists them.
