# Placement: where parts go on the board

## Placing

```sh run=divider
ryueda board place main R3 --at 4.5,7 --rotation 90
ryueda board place main R3 --at 4.5,7 --side bottom
ryueda board place main R3 --at 4.5,6
ryueda board place main R3 --near R1/1 --within 3mm
ryueda board place main R3 --edge top --within 1mm
```

- **`--at X,Y`.** Puts the footprint's origin there, in the board's frame (x right, y up; bare numbers in the project's unit).
- **`--rotation A`.** Degrees counterclockwise, seen from the top.
- **`--side bottom`.** Mirrors the part about its own y axis, then turns it by `--rotation`.
- **`--near REF --within D`.** The legaliser finds the nearest free spot on the placement grid. The constraint is kept, and checked on every later write. The part's designator must be clear there too: if it isn't, the legaliser moves it to the first clear site and says so in `legalised.designator`. A designator you placed with `--ref-at` is never moved; the spot is skipped instead.
- **`--edge SIDE`.** Against a side of the board.
- **Several at once.** `--ops` places several parts, all or nothing (`board place --help` gives the shape). Parts placed in one request don't see each other's new places, so place them in turn when they must not overlap.

## How big a part is

`ryueda footprint show <footprint>` answers `courtyard` (`top`, `bottom`: `box` and `open`) and `bbox` (`pads`, `all`), in the footprint's own frame. Use them to space parts. `board near main R1 --within 2mm` lists what is close to a part.

## Groups, finding sites, measuring

```sh run=divider
ryueda board place main R3 --near R1/1 --within 3mm --group pair
ryueda board group list main
ryueda board find-site main --part R3 --near R1
ryueda board find-site main --designator R3
ryueda board measure main R1/1 R2/1
ryueda board describe main
```

- **`find-site`.** Answers legal places, each judged by DRC, with the exact `--ops` that would write it. It writes nothing. `--near` takes a reference or a point (`--near 12,8.5`). When no place is legal it is refused with `site_none`: `tried` places, and `blocked` counts what stopped them by code, with the references. A part is judged by what it adds, so an error already on its net doesn't count. `--designator REF` finds where a designator's silk fits. `--part` also answers where the part is now, marked `current`, with `legal` and, when it isn't, the `findings` it has; legal sites come first, then by `ratsnest_nm`, the unrouted length the part would leave, which counts a net a pour already joins as done.
- **`board describe`.** Gives the board in words: each part with its neighbours.
- **Taking a part off.** `board unplace main R3` takes it off the board (its tracks become ratsnest).

## Rooms

```sh run=divider
ryueda board room add main --rect 0,0,10,10 --parts '{"part": "R*"}' --id dividers
ryueda board room edit main dividers --sides top --strict
ryueda board room edit main dividers --sides both --no-strict
ryueda board room delete main dividers
```

A room is an area holding the parts `--parts` names (a query over parts: `category`, `footprint`, `part`, `all`, `any`, `not`, `everything`), on the sides `--sides` lists (top, bottom or both, the default). `--strict` keeps every other part out. A room is also a rule scope: `{"region": "dividers"}` takes what lies wholly inside it, `{"touching": "dividers"}` what reaches into it. A part the room names that isn't wholly inside is `room_outside`; another part inside a strict room is `room_intruder`. Like a rule, a room's write is never refused for the findings it makes. An unknown room is `board_room_not_found`.

## Designators on silk

Designators are judged against pads' openings (`silk_over_pad`, an error at the preset's 0.15 mm), tented vias (`silk_over_via`), other silk, the rest of their own part's too, such as a pin 1 mark (`silk_overlap`, also under a part: `designator_under_part`), the edge (`silk_off_board`), their size (`silk_text_small`, an error) and the way they read (`designator_unreadable`). `silk_text_small`'s message prints its own commands, the height set on the placement and the stroke on the footprint: run each as given (a bare integer in a `size` is nanometres, so write `"1 mm"`). Every other such finding's `details.fixes[0].command` clears it: run it as given (`board place main R3 --ref-at X,Y --ref-rotation 90`); `fixes_none: "no_room"` means hide the designator instead. `--ref-at` is in the part's own frame, not the board's (#1488), and in `--ops` a bare integer angle is millidegrees while a string carries its unit (`"90 deg"`), as `find-site`'s ops write it. `--ops` merges `fields.reference` key by key, so `{"ref":"R3","fields":{"reference":{"hidden":true}}}` keeps its place. `--ref-mirror true|false` says whether the designator reads mirrored in the part's own frame; a bottom part's flip mirrors it again, so leave it out unless an import or a drawing asks for it (#1814). Board text takes `--mirror true|false` the same way (`board text add`), over its layer's rule: bottom-layer text reads mirrored. `--justify left|right` aligns the lines of a text of several (`--at` stays the centre of them all); `board drawing edit --ops '{"justify":null}'` centres them again. A footprint's own silk art near its own pads is only a warning (`details.own_art`). Then render `--layer silk.top` and look.
