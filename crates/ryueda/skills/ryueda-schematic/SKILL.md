---
name: ryueda-schematic
description: Use when building or changing a schematic with ryueda - adding blocks, components, nets, rails, ports and hierarchy, connecting pins, arranging sheets with place instructions, rendering a sheet to look at it, or fixing ERC and lint findings.
---

# Schematics in ryueda

A design is a root **block**. A block holds **components** (library components placed), **nets**, **ports** and **instances** of other blocks. **Rails** (VIN, GND) are project-wide nets. You write the connectivity. ryueda draws the sheets, and your **place instructions** steer how it draws them.

The examples continue the divider from the `ryueda-start` skill: block `top`, design `d`, net `OUT`, rails `VIN` and `GND`, and resistors `r1`, `r2`, `r3`.

## Build connectivity

```sh run=divider
ryueda rail add 3V3 --id v3v3 --voltage "3.3 V"
ryueda component add top --of myparts_r --id r4 --value 1k
ryueda connect top/r4/1 rail:3V3
ryueda connect top/r4/2 OUT
ryueda component show top/r4
ryueda netlist
```

- **IDs.** Give `--id` to every block, component, net and rail: readable IDs are what you type next.
- **Pins.** A pin is `<block>/<component>/<pin>`, by pin number or name (`top/u1/VDD`).
- **Nets.** `connect PIN NET --new` makes the net in that block when it doesn't exist.
- **Unconnected pins.** `nc top/u1/5` marks a pin not connected, so ERC stops reporting it.
- **Values.** `--value 10k` is the text printed on the sheet. Typed parameters take units: `--param "resistance=10 kOhm"`. Change either with `component edit`.
- **Moving pins.** `connect PIN NET` moves a pin that is already on a net. `net join <block>/<net> INTO` moves every pin of a block's net onto another net or a rail; its first argument can't be a rail. It doesn't move board copper, so a net with tracks, vias or pours is refused (`board_net_not_found`, with a `hint`): move the copper and join in one batch (`ryueda docs board/renetting`). `disconnect` takes one pin off.
- **Changing a rail or net that is already routed.** The board's copper keeps the old net until you change it: see "Moving copper to another net" in the `ryueda-board` skill (`ryueda docs board/renetting`).

## Look at it

```sh run=divider
ryueda layout
ryueda render --out sheet.png --fit --scale 8
ryueda describe
```

Open the PNG and look at it. `describe` gives the same sheet in words (each part's neighbours, the nets, the instructions in force, and the lint score) when you can't view images.

## Arrange it

Instructions last until released. Name parts by designator, and pins as `R1.2` or `U3.VDD`:

```sh run=divider
ryueda place top "beside R2 R1 right"
ryueda place top "align R1 R2 row"
ryueda place top "net OUT label"
ryueda place top "release R2"
ryueda describe
```

`place top --move "shift R1 down 2"` moves R1 two grid steps (1.27 mm each, 1 to 40 at a time), once. Every instruction, and what to do when one is refused: [place instructions](references/place-instructions.md).

## Check it

```sh run=divider
ryueda erc
ryueda lint
```

`ryueda check` runs ERC and checks every board too. A component added after the board was made is `board_unplaced` there, an error, until you place it (see `ryueda-board`).

`erc` lists findings with an ID, a code and the references involved. Fix them, or accept one with `erc waive <ID> --reason "…"`. What each finding means and how to fix it: [ERC and lint](references/erc-and-lint.md).

Your own checks (naming, decoupling, placement, text), in layers from your organisation's down to your own, with `lint rule add` and `lint test`: [rules](references/rules.md).

## More

| Read | When |
|---|---|
| [hierarchy](references/hierarchy.md) | blocks inside blocks, ports, buses, instances, designators |
| [place instructions](references/place-instructions.md) | arranging a sheet, or a refused instruction (`not_held`, `usage`) |
| [ERC and lint](references/erc-and-lint.md) | a finding to fix or waive |
| [rules](references/rules.md) | writing your own lint checks, and `user_*`, `lint_rule` and `lint_mandatory` findings |
| skill `ryueda-parts` | the parts themselves: library components, symbols, footprints |
| skill `ryueda-board` | the board, once the schematic checks clean |
