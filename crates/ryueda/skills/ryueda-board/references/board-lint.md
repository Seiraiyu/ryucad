# Board lint: the score and its rules

```sh run=divider
ryueda board lint main
ryueda board lint main --code pcb_detour --code pcb_bends
ryueda board lint main --explain pcb_detour
```

- **The answer.** `score` (`value` out of 100, `points`, `parts`, and `per_region` for rooms and schematic blocks) and `findings`, most points first. Each finding names its `refs` and, in `details`, what it `measured`, its `limit` and its `points`.
- **The score.** `100 - round(points * 10 / max(normalise_per, parts))`, never under 0. A finding's points are its rule's weight times its units (a bend, a part, a via).
- **Narrowing.** `--region input` takes a room or block; `--code` takes rules; `--brief` gives counts and the first five. `--code` narrows the findings listed, not the score.
- **`--explain CODE`** gives a rule's what, why and fix, and its weight, severity and thresholds as they stand. `judged_by` is what it judges (`part`, `net`, `board`…): a scope asks what that knows.

## The rules

| About | Codes |
|---|---|
| Placement | `pcb_decap_far`, `pcb_idiom_apart`, `pcb_rotation_mixed`, `pcb_pin1_inconsistent`, `pcb_off_grid`, `pcb_out_of_line`, `pcb_connector_inward`, `pcb_crowded`, `pcb_access_blocked` |
| Routing | `pcb_detour`, `pcb_bends`, `pcb_jog`, `pcb_right_angle`, `pcb_offaxis_entry`, `pcb_via_near_pad`, `pcb_under_part`, `pcb_vias_per_net`, `pcb_split_crossing`, `pcb_unreferenced`, `pcb_width_for_current` |
| Planes | `pcb_plane_fragmented`, `pcb_swiss_cheese`, `pcb_copper_imbalance`, `pcb_stitching_sparse` |
| Silk | `pcb_designator_far`, `pcb_designator_style`, `pcb_polarity_mark_missing`, `pcb_board_text_missing` |

A tuned net (a length rule or match group) isn't judged for detours or bends: its meanders are asked for.

## After each write

A board write's answer holds `lint: {score, delta, added, removed}` beside `drc`. A negative `delta` means the write made the board worse. Its score can stand well above `board lint`'s: finding a pour's narrow necks is too slow for every write, and `leaves_out` says so when the board has a pour. To work to a score, read `board lint`'s.

## Preferences

```sh run=divider
ryueda board lint configure main --weight pcb_bends=2 --dry-run
ryueda board lint configure main --param pcb_decap_far.loop_max=8mm --severity pcb_off_grid=off
ryueda board lint configure main --param pcb_decap_far.loop_max=default --severity pcb_off_grid=default
```

- These are the board's, kept in `boards/<board>/lint.json`. `default` puts a value back, and a file with nothing left in it goes.
- `--severity CODE=error` makes the rule's findings fail `ryueda check`; `off` drops them from the score.
- Change a threshold because the board needs it, never to lift the score.

## By scope

A preference can hold for some of the board: a room's own threshold, a lighter price for the connectors.

```sh run=divider
ryueda board room add main --rect 0,0,10,10 --parts '{"part": "R*"}' --id analog
ryueda board lint configure main --id analog --scope '{"region": "analog"}' --param pcb_designator_far.reach=1mm --weight pcb_designator_far=4
ryueda board lint main --explain pcb_designator_far --ref R1
ryueda board lint configure main --remove analog
```

- `--scope` takes what a scoped board rule takes: a net, class, layer, side, part, footprint, region. The scope must be something the rule's subject answers: a designator has no net, so `{"net": …}` on a designator's rule is refused, naming the terms it takes.
- Where two scopes hold, the higher `--priority` wins. `--explain CODE --ref REF` says which value judged that thing and where it came from.

## The project's, and the organisation's

```sh run=divider
ryueda board lint configure --project --param pcb_decap_far.loop_max=6mm
ryueda board lint configure --project --mandatory pcb_decap_far
ryueda board lint configure --project --not-mandatory pcb_decap_far
```

- `--project` sets every board of the project (`lint.json`); `--org` sets the organisation's library (`style.json`) for every project that names it as `schematic.style_from`. The nearest wins: the board, then the project, then the organisation, each layer's scoped preferences before its plain ones.
- `ryueda style lock lint.board.weights.CODE`, in the organisation's library, keeps its value: a board or project that sets it is refused with `style_locked`.
- A `--mandatory` rule's findings are DRC errors as well (`lint_mandatory`): `board drc`, `check` and `board export` fail until they are mended or waived. Lower layers can't change its weight, severity or thresholds, by scope or otherwise: that is `style_locked`. The layer that makes it mandatory can still set thresholds by scope.
- A pour's narrow necks are only looked for by `board lint`, so a mandatory `pcb_plane_fragmented` doesn't count them.

## Your own rules

```sh run=divider
ryueda board lint rule test '{"id": "level", "what": "Passives level or upright", "select": {"all": [{"kind": "part"}, {"part": "R*"}]}, "require": {"rotation": [0, 90]}}'
ryueda board lint rule add --json '{"id": "level", "what": "Passives level or upright", "select": {"all": [{"kind": "part"}, {"part": "R*"}]}, "require": {"rotation": [0, 90]}, "weight": 2}'
ryueda board lint rule list main
ryueda board lint main --code user_level
ryueda board lint rule edit project:level --weight 4 --dry-run
ryueda board lint rule remove project:level
```

`select` names one `kind`, alone or in an `all` with the terms a scope takes; each object has one key. `require` is one of:

| Of | Requirement | Example |
|---|---|---|
| anything with copper or a body | `distance` | `{"distance": {"of": {"part": "U1"}, "max": "3mm", "by": "edge"}}` |
| parts | `rotation` | `{"rotation": [0, 90]}` |
| parts, silk, text | `on_side` | `{"on_side": "top"}` or `{"on_side": {"same_as": {"part": "U1"}}}` |
| parts, vias | `lined_up` | `{"lined_up": {"with": {"part": "J1"}, "axis": "x", "within": "0.1mm"}}` |
| anything with copper or a body | `board_edge` | `{"board_edge": {"min": "3mm", "edge": "left"}}` |
| tracks, vias, pours, nets | `on_layers` | `{"on_layers": ["top"]}` |
| nets | `vias`, `corners`, `length_ratio` | `{"vias": {"max": 2}}`, `{"length_ratio": {"max": 1500}}` (per mille) |
| silk, text | `reads`, `text_height` | `{"reads": ["bottom", "right"]}`, `{"text_height": {"min": "1mm"}}` |

- `of`, `with` and `same_as` mean the nearest thing they select.
- Rules come in the same layers as a schematic's (`--org`, `--library ALIAS`, the project, `--personal`), and `lint rule` and `board lint rule` write the same files. Your own `--personal` rules are said under `personal` and are never in the score or `check`.
- **From a review comment.** `ryueda board lint rule add --from-comment comment/<id> --require '{"rotation": [0]}'` takes the comment's words and what it is pinned to, and records it as `evidence`. The rule stands when the comment goes.

## What it steers

`board place` and `board route` use the score to choose between places, or sides of an obstacle, that are equally near or short, your personal rules counted. The answer's `preferred` says so and names what it was chosen over. `--prefer nearest` asks no lint; `board place --prefer lint` looks up to 1 mm farther for a better score. `route --candidates` and `find-site --part` give each `lint_points`.
