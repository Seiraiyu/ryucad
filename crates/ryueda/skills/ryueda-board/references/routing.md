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
- **Shape.** `--through X,Y` is a waypoint (repeat for several). `--via X,Y` (or `near:REF`, the nearest legal place) changes layer onto its `--to-layer`, in order; steps follow the command line's order across `--through` and `--via`; the route starts on `--layer`, which must be a layer its first end is on (a top pad: `top`). `--corners 45` (the default), `90`, `any` or `arc` (with `--radius`).
- **Width and vias.** These come from the rules unless given (`--width`).
- **`--mode`.** `shove` (the default) pushes other nets' unlocked tracks aside. `walkaround` goes round everything. `strict` refuses any obstacle.
- **When a route is refused.** A refusal is searched for alternatives first (`--search off` turns that off). When it still fails, the error says why; see the table below.
- **Order.** `--ops` takes the same steps as JSON: `"steps": [{"through": [x, y]}, {"via": [x, y], "to_layer": "bottom"}]`.
- **Unrouting.** `board unroute` takes parts, pads, `track/<id>`, `via/<id>` or `--net` (a comma list works: `--net gnd,SDA`). Its answer's `removed` is what went, and `kept` lists the tracks and vias it met and kept, each with `why`: `locked`, `pour`, `hole` or `graphic` (what it touches, in `by`), or `junction` (it meets three items or more). `board swap`'s `stranded` copper says the same in `stranded_why`.

## By hand: tracks and vias

```sh run=divider
ryueda board track add main --net out --layer top --path R1/2 4.5,4 R2/1 --dry-run
ryueda board via add main --net out --at 4.5,1.5 --dry-run
ryueda board find-site main --via --net out --for R1/2 --count 1
```

`track add`, `track edit`, `via add` and `hole add`, like every write, refuse a write that adds a DRC error (`route_blocked`, with the findings); `--allow-errors` writes anyway and lists them in `allowed`. Use `--dry-run` and read its `checks.boards[].drc.added` first. `find-site --via` gives legal via spots with the `--ops` to write them. Edit with `track edit|drag|delete` and `via move|delete`; `board unroute main R3` takes a part's tracks off (a junction that other routes use stays).

## Differential pairs and length

```text
ryueda net edit top/usb_p --pair-with usb_n --polarity p
ryueda board pair main usb_p --from J1 --to U1 --layer top
ryueda board tune main usb_p --pair --skew
ryueda board tune main clk --target 30mm --side both
```

- **`board pair`.** Routes both halves as one coupled path, at the rules' `pair.width` and `pair.gap` (or solved from an impedance target). Skew, uncoupled length and gap show in the answer's `drc`; they don't refuse.
- **`board tune`.** Adds meanders to a track's segment to reach `--target`, or `--match` the class's longest net. `tune_no_room` means the meanders don't fit there: try `--side`, a smaller `--amplitude`, or another `--segment`.

## Errors

| Code | It means | Do this |
|---|---|---|
| `route_blocked` | DRC would reject the route; `details.findings` and `details.by` name the blocker, `details.fix` what to try | move it, waypoint round it, change layer, or loosen a rule if the person agrees |
| `route_crosses` | the path crosses another net on this layer | `--via X,Y --to-layer bottom` before the crossing |
| `route_ambiguous` | walkaround could go either side | `--through X,Y` on the side you want |
| `tune_no_room` | the meanders aren't legal where they would go | another side, segment or amplitude |
| `tune_short` | the segment can't reach the target | tune a longer segment, or route longer first |
