# Board lint: the score and its rules

```sh run=divider
ryueda board lint main
ryueda board lint main --code pcb_detour --code pcb_bends
ryueda board lint main --explain pcb_detour
```

- **The answer.** `score` (`value` out of 100, `points`, `parts`, and `per_region` for rooms and schematic blocks) and `findings`, most points first. Each finding names its `refs` and, in `details`, what it `measured`, its `limit` and its `points`.
- **The score.** `100 - round(points * 10 / max(normalise_per, parts))`, never under 0. A finding's points are its rule's weight times its units (a bend, a part, a via).
- **Narrowing.** `--region input` takes a room or block; `--code` takes rules; `--brief` gives counts and the first five. `--code` narrows the findings listed, not the score.
- **`--explain CODE`** gives a rule's what, why and fix, and its weight, severity and thresholds as they stand.

## The rules

| About | Codes |
|---|---|
| Placement | `pcb_decap_far`, `pcb_idiom_apart`, `pcb_rotation_mixed`, `pcb_pin1_inconsistent`, `pcb_off_grid`, `pcb_out_of_line`, `pcb_connector_inward`, `pcb_crowded`, `pcb_access_blocked` |
| Routing | `pcb_detour`, `pcb_bends`, `pcb_jog`, `pcb_right_angle`, `pcb_offaxis_entry`, `pcb_under_part`, `pcb_vias_per_net`, `pcb_split_crossing`, `pcb_unreferenced`, `pcb_width_for_current` |
| Planes | `pcb_plane_fragmented`, `pcb_swiss_cheese`, `pcb_copper_imbalance`, `pcb_stitching_sparse` |
| Silk | `pcb_designator_far`, `pcb_designator_style`, `pcb_polarity_mark_missing`, `pcb_board_text_missing` |

A tuned net (a length rule or match group) isn't judged for detours or bends: its meanders are asked for.

## After each write

A board write's answer holds `lint: {score, delta, added, removed}` beside `drc`. A negative `delta` means the write made the board worse. It leaves out the narrow necks of pours, which only `board lint` looks for, so its score can stand a little above `board lint`'s.

## Preferences

```sh run=divider
ryueda board lint configure main --weight pcb_bends=2 --dry-run
ryueda board lint configure main --param pcb_decap_far.loop_max=8mm --severity pcb_off_grid=off
ryueda board lint configure main --param pcb_decap_far.loop_max=default --severity pcb_off_grid=default
```

- They are the board's, kept in `boards/<board>/lint.json`. `default` puts a value back, and a file with nothing left in it goes.
- `--severity CODE=error` makes the rule's findings fail `ryueda check`; `off` drops them from the score.
- Change a threshold because the board needs it, never to lift the score.
