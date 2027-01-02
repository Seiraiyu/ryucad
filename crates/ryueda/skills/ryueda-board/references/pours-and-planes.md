# Pours and planes: copper areas, thermals, keepouts

## A plane

```sh run=divider
ryueda board pour add main --net rail:gnd --layer bottom --whole --id gnd
ryueda board show main --pours
ryueda board drc main --brief
```

- **Where.** `--whole` fills the board, `--rect X0,Y0,X1,Y1` an area, and `--contour JSON` a shape (lines and arcs).
- **Overlap.** `--priority N`: higher pours fill first, and a lower one clears them.
- **Clearance and width.** `--clearance` to other nets (the rules' `pour.clearance` when absent); `--min-width` drops necks narrower than that, and widens thermal spokes asked narrower: the write warns `rule_overridden`, and names the width that lets them be.
- **Pads.** `--connect thermal` (the default, with `--thermal-gap` and `--thermal-spoke`), `solid` or `none`; `--spokes 2|3|4` and `--spoke-angle 0|45`. The rules' `connect.*` and scoped rules override per pad, net or plane (`stackup-and-rules.md`).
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
| `pour_thermal_starved` | a pad joins its pour by fewer spokes than wanted (`details.wanted`: 2, or the `connect.spokes` stated; `details.rule` says where) | clear the copper or keepout beside the pad; else a smaller `connect.gap` or `connect.spoke` for that part's pads alone (`board rules add`, as the message writes it); else `connect.style=solid` for them, which takes more heat to solder. Where the pour's own `--min-width` or `--clearance` raised what was asked, the message says so: lower that first |
| `pour_neck` | a plane narrows below `plane_neck_min` (`details.width_nm`, `details.at`) | move the copper or keepouts that pinch it, or widen the gap they leave |
| `drc_reference_split` | a track runs over pours of two nets on the layer next to it (`details.nets`): its return current must jump the gap | route it over one pour, join the pours, or place a capacitor between the pours' nets within `return_stitch_max` of `details.at` |
| `pour_empty` | the pour fills nothing its net reaches (every island removed) | check its net, layer and area; on a plane layer, give its net pads or vias there to join |

`ryueda errors <code>` gives each finding's details.
