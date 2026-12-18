# The traps, one line each

- **An `npth` pad's drill needs its shape** (#1574): a footprint op with `"kind":"npth"` and `"drill":{"diameter":"3"}` is refused as "not a pad: missing field `shape`" at `/ops/0`, though the pad has its shape; write `"drill":{"shape":"round","diameter":"3"}`.
- **`--ref-at` is in the part's frame** (#1488): `board place main R1 --ref-at X,Y` places the designator in the footprint's own frame (turned with the part), not the board's, though older advice reads like board coordinates; give the offset from the part's origin before rotation, then check with `board render main --layer silk.top`.
- **A `board place` whose designator lands on a pad is refused** (`route_blocked`, `silk_over_pad`, 16.B): run the refusal's `details.fixes[0].command`, which places it clear in the part's frame, or move the part.
- **`net N wire` refused with nothing to cross** (#1482): the place instruction `net OUT wire` can be refused as crossing too many others when nothing would cross; draw the net with `net OUT label` instead.
- **Every board command needs the board's ID** (#1551): even in a project with one board, write it each time (`ryueda board list` gives it).
- **One object, several spellings** (#1555): the brief and ERC say `d:r1`, blocks `top/r1`, board findings `main:R1`, and people `R1`, and not every command takes every form; use the form the command's `--help` names, and the naming table in `ryueda-start`.
- **`--dry-run` only on board writes** (#1548): `footprint edit`, `libcomp edit`, `net join` and other design and library writes refuse `--dry-run` with `invalid_param`; write them, read the answer's `boards[].drc.added`, and `ryueda undo` (through the daemon) if they add errors.
- **`board route --ops` takes one object, not a list** (#1595): `find-site`'s `ops` paste as they are; wrapped in `[ ]` they are refused as "a route needs --from"; other commands' `--ops` are lists.
- **`ref_rotation` in `--ops` is millidegrees** (#1666): `board place --ref-rotation 90` is degrees, but `"ref_rotation": 90` in `board place --ops` (the shape `find-site --designator` answers) is 0.09°; write `90000` there.
- **DRC doesn't check manufacturability yet** (#1577): annular rings, acid traps, silk on pads and drill-to-copper are not checked; check them by eye on renders, as `ryueda-board`'s release checklist says.
