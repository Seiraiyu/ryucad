# Place instructions: arranging a sheet

`ryueda place <block> "instruction" ["instruction" …]` adds instructions to a block's layout, and ryueda lays the sheet out again to honour them. Each instruction lasts until you release it. The answer holds `added` (the instructions' IDs, `i4`…) and the block's description, the same as `describe`.

Quote each instruction as one argument. A title or note with spaces is quoted again inside it: `'region "Resistor ladder" R1 R2'`. Name parts by designator (`U3`), a unit as `U1:2`, an instance as `instance:<id>`, a component by its ID alone as `component:<id>` (where the ID is also an instance's), a port as `port:SDA`, a region as `region:r2` or its title, pins as `U3.4` or `U3.VDD`, and nets by name or `rail:<name>`.

## Every instruction

```text
sheet X... SHEET                      put parts on a sheet (made if new)
sheet rename SHEET NAME
paper SHEET SIZE [landscape|portrait]
beside X... Y left|right|above|below  next to Y
near X... P                           close to a part or pin P (a pin: one network off it)
align X... row|column                 on one row or column
group X...                            kept together
edge X... left|right|top|bottom       against the sheet's edge
orient X... 0|90|180|270 [mirror]
text X... refdes|value|both left|right|above|below
net N wire|label|port|bus             how a net is drawn
note REGION|SHEET TEXT                a text note
idiom X... KIND|none                  draw parts as a known idiom (divider, pull_up, …) or not
flow X... reversed                    signal flow right to left
shift X... up|down|left|right STEPS [alone]   a move only, given with --move: STEPS grid steps of 1.27 mm, 1 to 40
region TITLE X...                     a titled region round parts
region none X...
region REGION title TITLE
release X...|ID|net:N                 drop instructions about X, instruction ID, or a net's
```

**Lasting instructions and moves.** Every instruction but `shift` lasts until released. `--move "instruction"` applies one once and keeps the parts where it put them; `shift` is only ever a move. A plain `shift` takes the parts a part leads along with it (an IC its capacitors). With `alone` last, exactly the parts named move, exactly that far, and nothing else does; where that can't be, or a neighbour's label would be left without room, it is refused (`layout_rule`). A lasting instruction on such a part is kept, and may then say `not_held`. `place top --list` lists the lasting instructions and whether each holds.

**Fixes are tested first.** The answer's description offers a finding's `fixes` as place instructions, each tried before it is offered. `--skip-fix-trials` leaves the trials out, for a faster answer on a large sheet (hundreds of parts) when you won't use the fixes. What is written and the scores are the same. The answer, and every finding with fixes, then says `fixes_checked: false`: an untested fix may be refused, change nothing or cost more points than it saves, so run `ryueda describe` for tested ones, or try one with `--dry-run`. Without the flag, a finding past the 24 trials a block gets says `fixes_checked: false` too.

`ryueda place --help` has the same list, and it is the one to trust if this page and the binary differ.

## Examples

```sh run=divider
ryueda place top "beside R2 R1 right" "align R1 R2 row"
ryueda place top "orient R3 90" "text R3 value right"
ryueda place top "group R1 R2" "edge R3 right"
ryueda place top "net OUT label"
ryueda place top --move "shift R3 down 2"
ryueda place top --move "shift R3 left 3 alone"
ryueda place top --list
ryueda place top "release R3"
ryueda describe
ryueda render --out sheet.png --fit --scale 8
```

Then look at the PNG. `describe` lists each instruction with `holds` (true when the layout honours it) and the lint's score.

## When an instruction is refused

| Code | It means | Do this |
|---|---|---|
| `instruction_conflict` | two instructions can't both hold, such as two places for one part, or two styles for one net; `details.instructions` names them and `details.fixes` lists the ways out | send one of the `fixes` (often `release i3` and then your new instruction) |
| `invalid_param` | the text isn't an instruction (`details.form` gives the forms), or a `shift` given without `--move` | fix the words; steps are 1 to 40; quote the whole instruction; `--move "shift R1 down 2"` |
| `not_found`, `net_not_found`, `pin_not_found` | a part, pin, net or region it names doesn't exist | `ryueda component show top/r1`, or `describe` for the names on the sheet |

An instruction can be accepted but not held (`holds: false` in `describe`), when the layout can't honour it with the others. Release something, or give a looser instruction (`near` instead of `beside`).

## Laying out from nothing

```text
ryueda layout                       lay out every block that changed
ryueda layout --relayout top        lay out block top from nothing, keeping its instructions
ryueda layout --dry-run --render preview.png
```

`layout --dry-run --render FILE` draws what a layout would do, without writing it.
