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

## Hosted review

On a GitHub pull request, `ryueda review status`, `review threads`, `review comment` and `review renders` talk to the hosted review service (they need a GitHub token: `RYUEDA_REVIEW_TOKEN`, `GH_TOKEN` or `gh`). `ryueda review --help` lists them.
