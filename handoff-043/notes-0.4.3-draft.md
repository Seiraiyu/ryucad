**If you imported a board from IPC-2581 (on its own, or with an EDIF design through `--pcb`) or from Altium with an earlier version, run `ryueda import update NAME` once after you upgrade.** NAME is the import's name: its file is `imports/NAME.json`. The fixes to imports below reach a board you already have only through that update; upgrading alone doesn't change it. Then run `ryueda board drc BOARD` again. Until you update, `ryueda import check NAME` can fail on a board that passed before, because it now sees where the import is wrong.

**Controlled impedance is worked out against the plane, past any signal layer in between (#2393).** If your board has a controlled-impedance net on a layer with another signal layer directly above or below it, every version from 0.2.0 to 0.4.2 worked that impedance out wrong. It used the layer next door as the reference. Impedance read too low, so the widths and gaps ryueda solved were too narrow, and `board drc` passed them.

- How far off: 43.9 Ω where the line is 48.5 Ω, on a layer between a plane and another signal layer. On an outer layer over a signal layer, 54.4 Ω where it is 72.3 Ω. For 50 Ω on the first, ryueda solved 3.03 mil where 3.76 mil is right.
- Not affected: boards whose signal layers have only planes beside them. That is the usual 2-layer and 4-layer board.
- What to do: check such a board again with this version, and check the widths of one already made. If the board came from IPC-2581, run `ryueda import update NAME` first: the update is what records which layers are planes, and until then the impedance can still be wrong. A track that now fails `drc_impedance` was off its target all along.
- To see whether your board still needs the update: `ryueda board impedance BOARD --calc --layer LAYER --width WIDTH` now names the layers it used, in `references`. If one of them is a signal layer, run the update. If it still is one afterwards, the board has no plane on that side of the line.

**Stacked vias in an IPC-2581 import keep their own drill and layers (#2381).** Where a file stacks blind or buried vias of different nets at one place, 0.4.0 to 0.4.2 could give one of them the other's drill size and layers. If you sent such a board to fabrication, check those vias against the source file.

**Stacked blind vias that share no layer are no longer a `drc_hole_spacing` error (#2392).** Two holes are judged only where their drills run through a common copper layer. This one is in the check itself, so it needs no import update. If you waived such a finding, you now get a `waiver_unused` warning, and can remove the waiver.

**A board imported with blind or buried vias gets a preset that allows them (#2394).** For IPC-2581 and Altium imports, each such via was a `drc_via_span` error. Now the import says so once, as `import_blind_vias`. Your fabricator must still offer blind or buried vias, so ask before you order.

What the three via fixes did to the errors `board drc` gives on four public boards, imported with each version:

| Board | Errors in 0.4.2 | Errors in 0.4.3 |
|---|---|---|
| Zuken T4 | 10,483 | 8,792 |
| testcase11 | 160 | 70 |
| testcase12 | 62 | 25 |
| osm-l-bmc-som | 234 | 211 |

No warning count changed on them. The errors that are left are other findings.

**Known issue: after an edit, a running daemon's `board drc` can still keep or miss some findings.** The fixes are on main and come with a later minor version, not with 0.4.3:
- `silk_overlap` after a designator moves (#1913)
- `copper_acute_angle` after a track between two others is removed (#2183)
- rules scoped by `in_pour` after a pour is edited; an error can be missed (#2210)

For the full answer, run `ryueda check`, or `ryueda --no-daemon board drc BOARD`. `ryueda check`, `ryueda board export` and `ryueda release propose` always judge the board from scratch, so none of them lets such a missed error through.

Many settings still ignore a rule scoped by `in_pour` or by a room, in a check from scratch too (#2214). ryueda warns of each such rule (`rule_scope_unreliable`) in `board rules add`, `board drc`, `check`, `board export` and release packages. Don't rely on a rule it warns about: scope a copper, mask or via setting by `net` or `class` instead, and a silk or placement one by `part` or `footprint`.

Wording only: a clearance finding's `a_at` and `b_at` can be swapped (#2164). The finding and its verdict are right.

In the ryueda window, a click on **Show** on a library part's page can be lost while the page is still filling in, and now and then the sheet doesn't come forward after it. Click again. 0.4.2 has this too (#2543).

In the 3D board, if a part's model fails to load once, even for a passing reason, the part keeps its placeholder until ryueda's daemon restarts or ryucad is replaced. To bring the model back, run `ryueda daemon stop` in the project's folder, then open the 3D board again: the daemon starts by itself. 0.4.0 to 0.4.2 have this too (#2589).

Two speed targets are narrowly missed. Neither changes a result. On our timing machine, a rule change straight after an undo on the buck test board took up to 55 ms, against a target of 50 ms (#2487). With 64 scoped rules on a board, a track edit took 4.2 to 5.2 ms longer than without them, against a target of 5 ms (#2532). The code for the next minor version already meets that second target.

A release you made with an earlier version stays valid. If one of these fixes changes its board's findings, `ryueda release check --results` warns `release_result_changed`.

No file format changes from v0.4.2, and 0.4.2 still opens a project after `import update`. It keeps its own faults, though, so everyone sharing the project should move to 0.4.3.
