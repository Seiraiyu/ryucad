# Pours and planes: copper areas, thermals, keepouts

## A plane

```sh run=divider
ryueda board pour add main --net rail:gnd --layer bottom --whole --id gnd
ryueda board show main --pours
ryueda board drc main --brief
```

- **Where.** `--whole` fills the board, `--rect X0,Y0,X1,Y1` an area, and `--contour JSON` a shape (lines and arcs).
- **Overlap.** `--priority N`: higher pours fill first, and a lower one clears them.
- **Clearance and width.** `--clearance` to other nets (the rules' `pour.clearance` when absent); `--min-width` drops necks narrower than that.
- **Pads.** `--connect thermal` (the default, with `--thermal-gap` and `--thermal-spoke`) or `solid`.
- **Islands.** `--islands remove` (the default) or `keep`: copper the net doesn't reach.
- **Refilling.** A pour refills itself round new copper, and is never an obstacle to routing.

Edit it with `board pour edit main gnd …`, and delete it with `board pour delete main gnd`.

## Keepouts

```sh run=divider
ryueda board keepout add main --rect 0,0,2,2 --keep vias --keep tracks --id k1
ryueda board keepout add main --rect 7,7,9,9 --keep placements --layer top --id k2
ryueda board drc main --brief
ryueda board keepout delete main k1
```

`--keep` takes copper, tracks, vias, pads, pours, placements and holes. `--layer` takes top, in1…, bottom or all (the default). `--max-height H --side top` keeps out parts taller than H.

## Pour findings

| Code | It means | Do this |
|---|---|---|
| `pour_thermal_starved` | a pad joins its pour by fewer spokes than wanted | narrow `pour.thermal_gap` or `pour.thermal_spoke` (`board rules set`), clear the copper or keepout beside the pad, or `--connect solid` |
| `pour_empty` | the pour fills nothing its net reaches (every island removed) | check its net, layer and area; on a plane layer, give its net pads or vias there to join |

`ryueda errors <code>` gives each finding's details.
