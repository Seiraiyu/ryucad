# Moving copper to another net: changing a rail or net on a routed board

Moving pins to another net or rail by hand changes the schematic only. The board's tracks, vias and pours keep the net they were drawn on, so `check` reports `net_claim_mismatch` (copper claiming a net its pads aren't on) until you move them too. The commands below move everything in one write instead.

## A rail replaced by another

The divider's VIN becomes a 3.3 V rail:

```sh run=divider
ryueda rail add V3V3 --id v3v3 --voltage "3.3 V"
ryueda rail delete vin --reassign rail:V3V3
ryueda check
ryueda board drc main --brief
```

`rail delete <rail> --reassign <rail:X|block/net>` moves every pin, port, track, via, pour, channel and power port on the rail to the target, then deletes it: one write, one undo. Onto a block's net, everything on the rail must be in that block, and the block must occur once in each board's design. Without `--reassign`, `rail delete` is refused while anything (board items included) still uses the rail.

## Changing an ID

```text
ryueda net edit <block>/<net> --id NEW     a net's ID, in every file that names it
ryueda rail edit <rail> --id NEW           a rail's ID, likewise
```

Every file that names the old ID follows in the same write: pins, board copper, layouts, rules and waivers, simulations, comments and review records. `net rename` changes only the name people see.

## Single items

```text
ryueda board track edit main <track> --net NET
ryueda board via edit main <via> --net NET
ryueda board pour edit main <pour> --net NET
```

`NET` is `rail:<name>` or `<block>/<net>`. Moving one item can short it to the copper it touches; such a write is refused (`route_blocked`) unless `--allow-errors`.

## A routed net joined into another

`net join` moves pins, not copper, so it is refused (`board_net_not_found`) while a board has tracks, vias or pours on the net. Put the copper on the other net first and join last, in one batch, so nothing in between is judged:

```text
{"method": "board.track.edit", "params": {"board": "main", "track": "<track>", "net": "rail:gnd"}}
{"method": "net.join", "params": {"net": "top/out", "into": "rail:gnd"}}
```

The refusal's `details.faults` name each item by its file (`boards/main/tracks/<track>.json`), one line of the batch each; `board.via.edit` takes `via` and `board.pour.edit` takes `pour` in place of `track`. `ryueda batch ops.jsonl --dry-run` shows what DRC would then say.

## Anything else: a batch

When a change takes several writes whose middle states fail DRC (pins first, then their copper), put them in one batch. It is judged once, at its end, and undone in one step:

```text
ryueda batch ops.jsonl          one {"method": …, "params": …} a line; or - for stdin
```

The methods and params are the ones `--print-request` shows for each command. See the `ryueda-start` skill.
