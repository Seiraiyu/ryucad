# Hierarchy: blocks inside blocks, ports, buses, designators

A block is drawn once and placed as many times as you like: each placement is an **instance**. A block talks to its parent through **ports**. Rails (`rail:GND`) reach every block without ports.

## A child block with ports, placed twice

```sh run=divider
ryueda block create Filter --id filt
ryueda block edit filt --add-port IN:in --add-port OUT:out
ryueda component add filt --of myparts_r --id rf --value 1k
ryueda connect filt/rf/1 port:IN
ryueda connect filt/rf/2 port:OUT
ryueda net add top FILTERED --id filtered
ryueda net add top FILTERED2 --id filtered2
ryueda instance add top --of filt --id f1 --port IN=OUT --port OUT=FILTERED
ryueda instance add top --of filt --id f2 --port IN=FILTERED --port OUT=FILTERED2
ryueda netlist
```

- **Ports.** `--add-port NAME:DIRECTION` (in, out, bidirectional, power, passive). Inside the block a pin connects to `port:NAME`. On the instance, `--port NAME=NET` ties the port to a net of the parent (by ID or name, `rail:<name>`, another `port:<name>`, or `nc`).
- **The netlist.** It flattens the hierarchy. Each occurrence is named by its instance path (`f1/rf`, `f2/rf`), and designators are numbered per occurrence.
- **Designators of instances.** `instance add --suffix _A`, or `--offset 100` (R5 becomes R105), or a format with `--refdes`, sets how the occurrences' designators read. `annotate` numbers a design's designators in sheet order; `annotate lock R1` keeps one.

## Buses

```text
ryueda block edit <block> --add-bus NAME=NET,NET,…
ryueda block edit <block> --bus-nets NAME=NET,NET,…      the bus's whole list again
ryueda place <block> "net NAME bus"                      draw it as a bus
```

## Several designs

A project can hold several designs, each a name and a root block: `design create NAME --root BLOCK --id ID`, then `design list`. Commands that work on one design (`netlist`, `annotate`, `bom`, `review brief`) take the project's only design when none is named, and need it named when there are several.

## Renaming and restructuring

```sh run=divider
ryueda net rename top/filtered2 F2OUT
ryueda net add top SPARE --id spare
ryueda net join top/spare F2OUT
ryueda block edit filt --rename-port IN=SRC
```

| To | Do |
|---|---|
| rename a net | `net rename <block>/<net> NEWNAME` |
| merge two nets | `net join <block>/<net> INTO`: every pin of the first moves onto INTO (a net of the same block by ID or name, or `rail:<name>`), and the first is deleted |
| move a pin | `disconnect <pin>`, then `connect <pin> NET` |
| rename a block or a port | `block edit <block> --name NEW`, `--rename-port OLD=NEW`; a port can't share a rail's or a net's name (`net_name_duplicate`) |
| delete a block | `block delete <block>`, once no instance places it and no design is rooted on it |

Every write is one undo step, so `ryueda undo` takes back a step that went wrong.
