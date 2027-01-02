# Routing: tracks, vias, layer changes, pairs, length

## Routing by intent

`board route` builds a route from where to where, and DRC judges it before anything is written: legal, or refused with what blocks it.

```sh run=divider
ryueda board unroute main R3
ryueda board ratsnest main
ryueda board route main --from R1/1 --to R3/1 --layer top --dry-run
ryueda board route main --from R1/1 --to R3/1 --layer top --corners 90 --through 2.49,6
ryueda board route main --connection ratsnest:rail:gnd:0 --layer top --via 6.5,5.5 --to-layer bottom --via 5.5,6.8 --to-layer top --dry-run
```

- **Ends.** `--from` and `--to` each take a pad (`R1/1`), a via (`via/<id>`), a track's end (`track/<id>:end`), a point on a track (`track/<id>@X,Y`), or `X,Y`. `--connection ratsnest:<net>:<n>` takes both ends of the n-th unrouted connection (from 0) of `board ratsnest --net <net>`.
- **Shape.** `--through X,Y` is a waypoint (repeat for several). `--via X,Y` (or `near:REF`, the nearest legal place) changes layer onto its `--to-layer`, in order; steps follow the command line's order across `--through` and `--via`; the route starts on `--layer`, which must be a layer its first end is on (a top pad: `top`). `--corners 45` (the default), `90`, `any` or `arc` (with `--radius`). Under `90` every turn is a right angle, round an obstacle too; where only a 45° cut would fit, the route is refused.
- **Width and vias.** These come from the rules unless given (`--width`). A `--width` under what the rules ask of the net is refused with `details.width`: the rule that sets the least, and the width that passes.
- **`--mode`.** `shove` (the default) pushes other nets' unlocked tracks aside. `walkaround` goes round everything. `strict` refuses any obstacle.
- **When a route is refused.** A refusal is searched for alternatives first, across the board and by vias to other layers (`--search off` turns that off). An end on another layer is searched for too. When nothing passes, the refusal is `route_blocked` and `details.searched` says where it stopped. `best` is the guide that got furthest (its `steps`, `blocked_by` and `shortfall`), and `enclosed` is the point nearest the end when no way was found (`at`, `layer`, `distance_nm`, `blocked_by`). An empty `--candidates` answer's `why` says the same.
- **Plane layers.** A search keeps off inner layers another net's pour holds (planes). `--search-layers top,bottom,in2` lets it use the layers you name. A refusal's `fix` names the flag when a plane was left out. The answer's `searched.layers` lists what was searched.
- **Order.** `--ops` takes the same steps as JSON: `"steps": [{"through": [x, y]}, {"via": [x, y], "to_layer": "bottom"}]`.
- **Unrouting.** `board unroute` takes parts, pads, `track/<id>`, `via/<id>` or `--net` (a comma list works: `--net gnd,SDA`). Its answer's `removed` is what went, and `kept` lists the tracks and vias it met and kept, each with `why`: `locked`, `pour`, `hole` or `graphic` (what it touches, in `by`), or `junction` (it meets three items or more). `run` gives the commands that take it off (unlocked first where it is locked). `board swap`'s `stranded` copper says the same in `stranded_why`; its `wrote` lists the files whose bytes changed.

## By hand: tracks and vias

```sh run=divider
ryueda board track add main --net out --layer top --path R1/2 4.5,4 R2/1 --dry-run
ryueda board via add main --net out --at 4.5,1.5 --dry-run
ryueda board find-site main --via --net out --for R1/2 --count 1
```

`track add`, `track edit`, `via add` and `hole add`, like every write, refuse a write that adds a DRC error (`route_blocked`, with the findings; for an `--ops` list, `entries` gives the `index`, from 0, of each entry they name); `--allow-errors` writes anyway and lists them in `allowed`. Use `--dry-run` first and read its `checks.boards[].drc`: `added_errors` (`count`, `codes`) is the errors this write adds, `added` lists every finding, warnings too, and `export` says whether the whole board could be exported after it (`refused` for any error, an old one too). `ok: true` only means the command ran. `find-site --via` gives legal via spots with the `--ops` to write them, those clear of silk first: one under silk carries `silk` (`owner`, and whether it is a `designator`). `board fanout` keeps its vias `pcb_via_near_pad.gap_min` (board lint's, 0.25 mm by default) from surface pads of their net where there is room; where there isn't it keeps DRC's figure, and names each such pad under `nearer`. `board route` and `board fanout` also put their vias clear of silk when a near site is, and a fanned pad whose via is still under a designator says so with the `--ref-at` fix that moves it (`silk.fix`). Edit with `track edit|drag|delete` and `via move|delete`; `board unroute main R3` takes a part's tracks off (a junction that other routes use stays).

## Via styles and back-drills

```sh
ryueda board route main --from R1/1 --to R3/1 --layer top --via-style std --dry-run
ryueda board via add main --net out --at 4.5,1.5 --via-style micro --dry-run
ryueda board via edit main v1 --backdrill in1
ryueda board via edit main v1 --no-backdrill
```

- **`--via-style ID`.** One of the net's `via_styles`: the via takes its drill, diameter and span. A style the net hasn't is refused `invalid_param`.
- **`--backdrill L`.** Drills the via out from the far surface up to layer `L`, keeping `L`: on four layers `in1` drills out `bottom` and `in2`. The drill is 0.2 mm over the via's unless `--backdrill-drill` says. It is refused where the via's net meets it on a layer it would drill out, or where it removes nothing; `--no-backdrill` takes it out. The export writes a non-plated Excellon file per span (`backdrill-l3-l4.drl`) and an IPC-2581 drill layer for it, only when a via holds a back-drill.

## Lanes: several nets side by side

`board lanes` lays the nets you name as parallel tracks at one pitch along your waypoints, all in one change or none. You choose the nets and the way; ryueda works out the pitch, every lane's corners and the DRC.

```sh run=divider
ryueda board lanes main --net out --net rail:vin --through 2,7.5 --through 6,7.5 --layer bottom --ends free --id bus --dry-run
```

```text
ryueda board lanes main --net sda --net scl --through 12,8 --through 30,8 --layer bottom --id bus
ryueda board route main --from track/bus-scl-0:end --to J4/3
```

- **Ends.** Each lane joins its net's one open connection, by a route in and a route out that are searched as `board route` searches. When a net has several, give `--from` and `--to` once for each `--net`, in order; the refusal lists them. `--ends free` lays the band alone: use it where parts crowd the band's ends, as beside a fine-pitch connector, then route each end on from `track/<id>:start` or `:end`.
- **Order.** Left to right along the band, as the nets' ends lie. `--order given` takes the `--net` order (the default with `--ends free`).
- **Pitch.** What the rules need between the neediest neighbours, rounded up to 0.05 mm; `pitch_nm.pair` names them. `--pitch` may be wider, never narrower.
- **The band goes where you put it.** It never goes round anything: a part or a hole in it is `route_blocked`. It pushes other nets' unlocked tracks and vias aside unless `--mode` is `walkaround` or `strict`. Entries and exits never push.
- **Not for a differential pair.** Its halves would run at the band's pitch, not the pair's gap (`drc_pair_gap` in `drc`): use `board pair`.
- **IDs.** With `--id bus`, a lane is `bus-<net>-0`, its entry `bus-<net>-in-0` …, its exit `bus-<net>-out-0` …

## Differential pairs and length

```text
ryueda net edit top/usb_p --pair-with usb_n --polarity p
ryueda board pair main usb_p --from J1 --to U1 --layer top
ryueda board tune main usb_p --pair --skew
ryueda board tune main clk --target 30mm --side both
```

- **`board pair`.** Routes both halves as one coupled path, at the rules' `pair.width` and `pair.gap` (or solved from an impedance target). Skew, uncoupled length and gap show in the answer's `drc`; they don't refuse. Both halves leave surface-mount pads straight, for the rules' `smd_to_corner`, before they come together. Where they can't, the pair is laid all the same and `straight` names each such pad with `why`: move the nearest waypoint farther from it, or reroute that end with `board route`.
- **`board tune`.** Adds meanders to a track's segment to reach `--target`, or `--match` the class's longest net. `tune_no_room` means the meanders don't fit there: try `--side`, a smaller `--amplitude`, or another `--segment`.

## Errors

| Code | It means | Do this |
|---|---|---|
| `route_blocked` | DRC would reject the route; `details.findings` and `details.by` name the blocker, `details.fix` what to try. When the narrowest gap is too narrow, `details.shortfall` gives the two sides, what it has and what it needs (`needs 0.38 mm between J2/A4 and J2/B8, has 0.2 mm`). Beside one obstacle, `between` starts with `the route`, and `what` (`copper`, `hole`, `edge`), `layer` and `clearance` (the rule) say what it was held to. When the route's own via would void a controlled track's reference plane, `details.vias` lists those vias and `details.by` the track. After a search found nothing, `details.searched.best` or `.enclosed` says where it stopped | for a shortfall, route narrower or move a side; a waypoint can't widen the gap. For a void, put the via farther from the track, or route without it |
| `route_crosses` | the path crosses another net on this layer | `--via X,Y --to-layer bottom` before the crossing |
| `route_crosses` with `pairs` | `board lanes`: these nets start in one order and end in the other | `--order given` (their ends then change layer), or route one of each pair alone |
| `route_blocked` with `net` and `part` | `board lanes`: which lane was refused, and its `entry`, `band` or `exit`; nothing was written. For the band, the message and `band` give its whole width and the rule that sets each lane's (a pair's lanes take `pair.width`) | `band`: move the waypoints or change `--layer`; `entry` or `exit`: `--ends free` and route that end yourself |
| `route_ambiguous` | walkaround could go either side | `--through X,Y` on the side you want |
| `tune_no_room` | the meanders aren't legal where they would go | another side, segment or amplitude |
| `tune_short` | the segment can't reach the target | tune a longer segment, or route longer first |

## Copper and SMT pad findings

Warnings unless a severity says otherwise; `drc_layer_pair` and `drc_neck` are errors. Rules in `stackup-and-rules.md`.

| Code | It means | Do this |
|---|---|---|
| `copper_antenna` | a track end touches nothing (`details.at`, `details.length_nm`) | route it on to what it should reach, or delete the stub |
| `copper_acute_angle` | a joint or a pour's drawn corner is sharper than `acute_angle_min` (`details.angle_mdeg`, `details.with`) | round the joint with another vertex, or reshape the pour's corner |
| `copper_sliver` | merged copper is narrower than `copper_sliver_min` somewhere (`details.at`, `details.width_nm`) | move the items apart or together so no thin strip is left |
| `drc_layer_pair` | a via spans layers `layer_pairs` doesn't name | delete it and `board via add` it again with `--from`/`--to` of a named pair, or name its span in the rules |
| `drc_neck` | a run of tracks narrower than their least width is narrower or longer than the `neck` rule lets it be (`details.broke`, `details.length_nm`) | widen or shorten the run, or put a via or its pad nearer; loosen `neck` only if the fab and the current allow it |
| `smd_to_corner` | a track bends nearer the pad than `smd_to_corner` (`details.at`) | leave the pad straight for that far before the bend |
| `smd_neck` | a track is wider than `smd_neck` of the pad face it enters | narrow the track at the pad (`board track edit --width`), or relax `smd_neck` for the part |
| `smd_entry` | a track enters a pad at a corner, a side the rule forbids, or off its axis by more than 1 µm (`details.broken`) | enter through the middle of a face the rule allows, along the pad's axis |
| `smd_to_plane` | a decoupling capacitor's pad is far from a via into its plane, or reaches none (`details.length_nm`, `details.via`) | add a via by the pad, or in it where `via_in_pad` allows |

## Routing rule findings

Warnings but `route_layer`, `drc_via_style`, `drc_creepage` and `drc_layer_clearance`, which are errors. Rules in `stackup-and-rules.md`.

| Code | It means | Do this |
|---|---|---|
| `route_layer` | a track is on a layer its net's `layers_allowed` leaves out | move it (`board unroute`, then `board route --layer`) |
| `drc_via_style` | a via is none of its net's `via_styles` | delete it and add it with `--via-style` |
| `route_via_count` | a net holds more vias than `vias_max` | route it with fewer layer changes |
| `route_via_match` | nets of a group or class with `vias_match` hold different numbers of vias (`details.vias`) | route the odd ones with as many layer changes as the rest |
| `route_corner` | a track turns other than `corners` allows | re-route it (`board route` takes the net's corners) |
| `route_topology` | the net's copper isn't its `topology` (`details.expected`, `details.found`) | unroute it and route the pads in the schedule's order |
| `route_stub` | a chain's branch to a pad is longer than `stub_max` | bring the chain past the pad |
| `route_exposed` | a net runs longer than `exposed_max` on the outer layers | route it inside |
| `route_parallel` | two nets run side by side too long (`details.length_nm`) | space them out or split the run |
| `via_stub` | a via's barrel runs past its last connected layer | `board via edit --backdrill`, or a blind via |
| `drc_delay` | a net's delay is outside its class's (`details.delay_ps`); uncertain where a layer has no εr | tune it, or give the stackup's `er_ppm` |
| `drc_creepage` | two nets are nearer than `creepage` over the surface (`details.points`) | move them apart, or cut a slot between them |
| `drc_layer_clearance` | two nets' copper on two layers is nearer through the board than `layer_clearance` (`details.points`) | move one aside, or a layer further away; keep a pour back with an area |
