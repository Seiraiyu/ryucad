# The traps, one line each

- **`--ref-at` is in the part's frame** (#1488): `board place main R1 --ref-at X,Y` places the designator in the footprint's own frame (turned with the part), not the board's, though `silk_ref_overlap`'s advice reads like board coordinates; give the offset from the part's origin before rotation, then check with `board render main --layer silk.top`.
- **`net N wire` refused with nothing to cross** (#1482): the place instruction `net OUT wire` can be refused as crossing too many others when nothing would cross; draw the net with `net OUT label` instead.
- **Every board command needs the board's ID** (#1551): even in a project with one board, write it each time (`ryueda board list` gives it).
- **One object, several spellings** (#1555): the brief and ERC say `d:r1`, blocks `top/r1`, board findings `main:R1`, and people `R1`, and not every command takes every form; use the form the command's `--help` names, and the naming table in `ryueda-start`.
- **`--dry-run` only on board writes** (#1548): `footprint edit`, `libcomp edit`, `net join` and other design and library writes refuse `--dry-run` with `invalid_param`; write them, read the answer's `boards[].drc.added`, and `ryueda undo` (through the daemon) if they add errors.
- **`board route --ops` and `board pair --ops` take one ask** (#1595): an object, or a list of exactly one, so `find-site`'s `ops` paste as they are; a second ask is refused at `/ops/1` (`ryueda batch` runs several); other commands' `--ops` take a list of any length.
- **`ref_rotation` in `--ops` is millidegrees** (#1666): `board place --ref-rotation 90` is degrees, but `"ref_rotation": 90` in `board place --ops` (the shape `find-site --designator` answers) is 0.09°; write `90000` there.
- **DRC doesn't check manufacturability yet** (#1577): annular rings, acid traps, silk on pads and drill-to-copper are not checked; check them by eye on renders, as `ryueda-board`'s release checklist says.
