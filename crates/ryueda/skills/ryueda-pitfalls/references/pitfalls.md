# The traps, one line each

- **Track, via and hole writes don't refuse DRC errors** (#1565): `board track add`, `board via add` and `board hole add` write even when they add an error (a via on another net's pad is written), though `board route` refuses the same; give them `--dry-run` first and read `drc.added`, or run `board drc main --brief` straight after.
- **An `npth` pad's drill needs its shape** (#1574): a footprint op with `"kind":"npth"` and `"drill":{"diameter":"3"}` is refused as "not a pad: missing field `shape`" at `/ops/0`, though the pad has its shape; write `"drill":{"shape":"round","diameter":"3"}`.
- **`--ref-at` is in the part's frame** (#1488): `board place main R1 --ref-at X,Y` places the designator in the footprint's own frame (turned with the part), not the board's, though `silk_ref_overlap`'s advice reads like board coordinates; give the offset from the part's origin before rotation, then check with `board render main --layer silk.top`.
- **`net N wire` refused with nothing to cross** (#1482): the place instruction `net OUT wire` can be refused as crossing too many others when nothing would cross; draw the net with `net OUT label` instead.
- **Every board command needs the board's ID** (#1551): even in a project with one board, write it each time (`ryueda board list` gives it).
- **One object, several spellings** (#1555): the brief and ERC say `d:r1`, blocks `top/r1`, board findings `main:R1`, and people `R1`, and not every command takes every form; use the form the command's `--help` names, and the naming table in `ryueda-start`.
- **DRC doesn't check manufacturability yet** (#1577): annular rings, acid traps, silk on pads and drill-to-copper are not checked; check them by eye on renders, as `ryueda-board`'s release checklist says.
