---
name: ryueda-board
description: Use when laying out a PCB with ryueda - creating a board and its outline, choosing a stackup or fab preset, setting design rules, placing parts, routing tracks, vias and differential pairs, pouring ground planes, fixing DRC findings, rendering the board to look at it, and exporting Gerbers, drill files, IPC-2581 or a PCBA for ryucad.
---

# Boards in ryueda

A board belongs to a design. Its frame is the outline's: x right, y up, in millimetres unless you give a unit. A `--rect W,H` board has its lower left corner at 0,0. Every board command names the board by its ID (`main` here).

The examples continue the divider from `ryueda-start`, whose board `main` holds R1, R2 and R3, routed.

## Make a board

```sh run=divider
ryueda preset list
ryueda board create Big --design d --rect 30,20 --preset jlc-4l --id big
ryueda board list
ryueda board rules show main
ryueda board rules set main clearance=0.15mm
```

A design can have several boards; each board command names its board's ID (`big`, `main`), which must be new (`duplicate_id` otherwise). The preset sets the stackup and the fab's limits. The rules (clearance, track widths, vias, classes, impedance) start from it. See [stackup and rules](references/stackup-and-rules.md).

## Place, then route

```sh run=divider
ryueda board show main --pads
ryueda board unroute main R3
ryueda board place main R3 --at 4.5,7 --rotation 180
ryueda board ratsnest main
ryueda board route main --connection ratsnest:rail:vin:0 --layer top --dry-run
ryueda board route main --connection ratsnest:rail:vin:0 --layer top
ryueda board route main --connection ratsnest:rail:gnd:0 --layer top
ryueda board status main
```

- **Placing.** `board place` puts the footprint's origin at X,Y, turned counterclockwise as seen from the top; `--side bottom` flips it. `--near R1/1 --within 3mm` lets the legaliser find a spot. More in [placement](references/placement.md).
- **What's left.** `board ratsnest` lists what is still unrouted, each connection named `ratsnest:<net>:<n>`.
- **Routing.** `board route` routes by intent, from `--from` to `--to` or along a `--connection`. It goes round or shoves what is in the way, and it refuses (`route_blocked`) anything DRC would reject. Try it with `--dry-run`, then send the same line without it. Layer changes, waypoints, pairs and length tuning: [routing](references/routing.md).
- **Done when.** `board status` shows `open: 0` once every net is routed.

## Check and look, every few changes

```sh run=divider
ryueda board drc main --brief
ryueda board render main --out board.png --ratsnest --findings
ryueda board render main --out bottom.png --layer copper.bottom
```

Open the PNGs. `--layer` draws only the layers you name (`copper.top`, `silk.top`, `mask.top`, …), and `--net out` highlights one net.

**Every board write refuses one that adds a DRC error**, placements, pours, keepouts and footprint edits included, as `board route` does: `route_blocked` with the `findings`, and nothing written. Unrouted nets and unplaced parts don't count. `--allow-errors` writes anyway and lists them in `allowed`; use it only for an error a later write settles, such as a part placed where a neighbour still is until you move it.

## How well it is laid out

```sh run=divider
ryueda board lint main --brief
ryueda board lint main --explain pcb_decap_far
```

DRC says what is wrong; `board lint` says what is poor, and scores the board out of 100: decoupling far from its pin, mixed rotations, detours, broken planes, unreadable silk. Aim for 80 or more. Every board write also answers its `lint` (`score`, `delta`, and the findings `added` and `removed`), so watch it fall. The rules, the score and the preferences: [board lint](references/board-lint.md).

## Finding things on the board

`ryueda query "kind=via net=rail:gnd" --board main` lists what matches: by kind, net, layer, class, value, tag, finding, or `within` a distance of other copper. `select --query` selects the same in a person's window. See [queries](references/query.md).

## Changing a net that is already routed

Moving pins to another net or rail leaves the board's copper on the old one. See [moving copper to another net](references/renetting.md).

## Ground planes

```sh run=divider
ryueda board pour add main --net rail:gnd --layer bottom --whole --id gnd
ryueda board drc main --brief
```

A pour refills itself around new copper. Thermals, keepouts and islands: [pours and planes](references/pours-and-planes.md).

## Fabrication drawings

```sh run=divider
ryueda board document create main --type fabrication
ryueda board document show main fab
```

One call writes a laid-out drawing for the fab (outline, drill marks, dimensions, drill, stackup and impedance tables, notes). Fill the notes' fields, check and export: [fabrication drawings](references/documents.md).

`--type assembly` writes the assembler's drawing (parts with designators, pin 1 and polarity, the BOM and DNP tables). `ryueda board document lint main` scores each sheet and offers fixes as edit ops; `board export` packages every document as a PDF: [assembly documents and the lint](references/documents.md#assembly-documents).

## Pick and place rotations

An assembler's viewer turns some packages from the rotation you placed: JLC's SOT-23-5 and SOIC-8 models lie 270° from KiCad's, its 0603 LED doesn't. A footprint carries the measured turn as an assembly correction, and `board export` adds it in that form's pick and place file (never in `-pos.csv`) and lists what it corrected under `assembly.corrected`. Set one only from a measurement, never a guess: `ryueda footprint edit sot23_5 --ops '[{"op":"set","assembly":"jlc","rotation":"270deg"}]'`, or on one library component `ryueda libcomp edit ldo --assembly-rotation jlc=270deg`. Measured in JLC's viewer on 2026-12-15 (`ryueda::board::assembly::MEASURED`): `Package_TO_SOT_SMD:SOT-23-5` 270, `Package_SO:SOIC-8_3.9x4.9mm_P1.27mm` 270, `LED_SMD:LED_0603_1608Metric` 0. Footprints imported from KiCad carry none until you set them.

## Before you call it done

Work through [the release checklist](references/release-checklist.md): DRC clean, each layer rendered and looked at, designators readable, what DRC doesn't check yet, then the outputs:

```sh run=divider
ryueda board export main --out fab
ryueda board export main --out ipc --format ipc2581
```

## Errors you will meet

| Code | It means | Do this |
|---|---|---|
| `route_blocked` | the route would add a DRC error; `details.findings` names it, `details.fix` what to try; a gap too narrow says by how much in `details.shortfall` | move the blocker, give `--through X,Y`, change layer with `--via X,Y --to-layer bottom`, or route another way; for a shortfall, route narrower or move a side, not a waypoint |
| `route_crosses` | the path crosses another net on that layer | `--via X,Y --to-layer bottom`, or go round with `--through` |
| `route_ambiguous` | walkaround could pass either side | a `--through X,Y` waypoint on the side you want |
| `board_document_not_found` | no such document on the board; `details.documents` lists them | `ryueda board document list main` |
| `drawing_reference_unresolved` | a dimension or leader names what isn't on the board; `details.candidates` lists what is | use one of the candidates |
| `board_not_found`, `board_reference_not_found`, `not_found` | no such board, part, pad or connection | `ryueda board list`, `ryueda board show main --pads`, `ryueda board ratsnest main` |
