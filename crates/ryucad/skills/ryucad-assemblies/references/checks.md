# Checking an assembly

```sh run=empty
ryucad init --unit mm
ryucad part create a
ryucad feature add a box --id b --param x=10 --param y=10 --param z=10
ryucad part create --assembly two
ryucad feature add two instance --id one --of a --fixed
ryucad feature add two instance --id other --of a --origin 5,0,0
ryucad interference two
```

- `interference` answers `interferences` (pairs sharing volume, with its
  estimate), `touching` and `clear`. Here the two boxes overlap by half.
- To look at a clash, `ryucad render two --xray --highlight <face>
  --out clash.png`, with a face of one of the pair: that part is solid and
  the rest glass (`ryucad docs start/loop`).
- `assembly sweep` steps a motion and reports where it collides.
- `check --interference` runs it with the rest of `check`.
- `rebuild <asm>` and `check <asm>` exit 1 when a part it places at
  `working`, at any depth, has a failing feature. `rebuild` lists each such
  part once under `placed` (in the error's `details`), with its failing
  `features`; `check` lists a `feature_failed` finding for each, with its
  `part` and the assembly as `in`. Mend the part, not the assembly.

## Fasteners

```sh run=empty
ryucad part create cap
ryucad feature add cap box --id b --param x=20 --param y=20 --param z=5
ryucad feature add cap point --id c --by coordinates --coordinates 10mm,10mm,5mm
ryucad feature add cap hole --id h --spec "CBORE ISO4762 M3 THRU" --target b --at cap/c
ryucad part create block
ryucad feature add block box --id b --param x=20 --param y=20 --param z=10
ryucad feature add block point --id c --by coordinates --coordinates 10mm,10mm,10mm
ryucad feature add block hole --id h --spec "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG" --target b --at block/c
ryucad part create --assembly joined
ryucad feature add joined instance --id base --of block --fixed
ryucad feature add joined instance --id lid --of cap --origin 0,0,10
ryucad fasteners joined
ryucad fasteners check joined
```

- `fasteners` lists the joints: aligned holes across parts in contact,
  each with its `members` (head, pass, thread, nut side, beyond),
  `grip_mm`, `free_mm` and `lengths` (the screw lengths that fit: one
  diameter of engagement, short of a blind thread's end or the next
  material; `source: common_practice`), and the screws in it.
- `fasteners check` warns `hole_unfastened`, `fastener_unholed`,
  `fastener_short`, `fastener_long`, `fastener_size_mismatch`,
  `fastener_misaligned` and `fastener_cannot_check`. Screws placed by
  hand are checked the same.
- `check --fasteners` runs it with the rest of `check`.
- `--min-engagement 1.5` for soft materials; `--holes` also lists holes
  with nothing on their line; `--instance <path>` keeps the joints under
  one instance.

### Placing what the check finds

`ryucad fasteners place <asm> --all --screw <SERIES>` places a screw in
every joint with none, of the shortest length on sale that fits: from the
catalogue cache (`ryucad components sync` first), or from
`components.json`'s `lengths` (format 2). The series needs its head's
dimensions in `components.json` either way. With no `--screw`, the head
hole's fastener intent picks the one series of its family there.

- A through joint needs `--nut <SERIES>`, and `--washer <SERIES>` puts a
  washer under the nut (into a thread, under the head), with
  `--head-washer` for one under the head too. The nut's and washers'
  height is added to the length.
- `--from other` puts the head at the other end of a joint with clearance
  at both.
- A hole pattern is placed once and followed; `--no-pattern` places each.
- `--dry-run` says what it would place. One `ryucad undo` takes the whole
  call back, and a refusal writes nothing.
- `--joint <id>` places one joint. Each `hole_unfastened` finding's fix is
  that command, and a `fastener_short` or `fastener_long` finding's fix,
  where a length on sale fits, is `--joint <id> --length <L>`, which
  re-lengths the screw in place, in the product code it was placed as.
- When two product codes sell the length chosen (`choose_product_code`),
  give the code: `--screw EDLA-S1`. Nothing fits:
  `fastener_no_length`, with the range and what is on sale.
