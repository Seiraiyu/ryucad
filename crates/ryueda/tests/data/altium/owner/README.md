# Altium fixtures made for ryueda's Altium import

Altium Designer files for ryueda 11 (design 1145: plans 11.C, libraries, and 11.D, projects),
made on 2026-12-06 in **Altium Designer Develop 26.12.2 (build 26.12.2.8)**, by DelphiScript
run inside Altium and by its own commands (the ECO, File > Fabrication Outputs > ODB++ Files,
Compile Integrated Library). Every file here was written by Altium except this README,
`.gitattributes`, `mkstep.py` and the `models/*.step` it writes, and the two `.LibPkg` files,
which were written by hand in the short form Altium opens and compiles (Altium never re-saved
them).

Everything here is ours and published under this repository's licence, Apache-2.0 (the
owner's decision, question 1575). No vendor or Altium-supplied library content was used:
the symbols, footprints and 3D models were drawn for these fixtures, and each 3D model is a
plain box written by `mkstep.py`. The part numbers and parameter values in `minimal-clean`
are the original board's own, as data.

`.gitattributes` keeps every byte as Altium wrote it (the project and library-package files
are CRLF text with a byte-order mark).

## minimal-clean/

ryudfm's committed `minimal-clean` board (`crates/ryudfm/tests/corpus/minimal-clean`, ODB++
only) had no Altium source; this is that board drawn again in Altium from its ODB++.

| File | What it is |
|---|---|
| `minimal-clean.PrjPcb` | The PCB project: the sheet, the board and both libraries (written by Altium; its `[GeneratedDocument]` entries name outputs under `Project Outputs for minimal-clean\`, which are not committed) |
| `minimal-clean.SchDoc` | The one sheet: J1, R1, R2, C1, C2, FD1-FD6; nets `+5` and `GND` by power port, and C2 pin 2's net left unnamed, which Altium names `NetC2_2` as the original does |
| `minimal-clean.PcbDoc` | The board, 50 x 30 mm, origin at its lower-left corner, two layers, placed and routed as the original |
| `minimal-clean.SchLib` | The four symbols: `RC0402FR-0730RL`, `CL32A107MPVNNNE`, `DF3E-3P-2V(21)`, `Fiducial` |
| `minimal-clean.PcbLib` | The four footprints, `R0402_HD`, `C1210_HD`, `DF3E-3P-2V(21)`, `Fiducial`, each with its STEP model embedded |
| `minimal-clean.LibPkg` | The integrated library package of the two libraries |
| `minimal-clean.IntLib` | That package compiled by Altium |
| `minimal-clean.tgz` | Altium's ODB++ 8.1 export of the board (inches; net list and components included; every copper, silkscreen, mask, paste, drill and mechanical layer), its root `odb/` as in the corpus original |
| `models/*.step` | The four models as written by `mkstep.py`, the same bytes the PcbLib embeds |

### Against the ODB++ original

The same in both: the outline (50 x 30 mm), the stackup (two copper layers of 0.5 oz on a
1.5 mm FR-4 core, er 4.3), every component's position, side and rotation, every pin's
position, the packages and their pads, the three nets with the same pins, all 27 tracks
(17 top, 10 bottom, 0.5 mm), the four vias (two of 1.1 mm with no net, one on `+5` and
one on `GND`) and the drills, the silkscreen and assembly layers' feature counts (within
one line of designator text), and every mask opening (0.254 mm beyond each pad and via,
3 mm round on the fiducials: the same apertures as the original's).

What differs, and why:

- **J1's pads have paste.** The original has none on them. Altium's scripting would not set
  a pad's paste to none, so they take the 0 mm paste rule: five paste pads more on `top_paste`.
- **No board-edge lines on the mask layers.** The original's `top_solder` and `bottom_solder`
  each carry four 1 mm lines along the board edge; this board's don't.
- **Courtyards have no centre marks.** The original's courtyard layers carry a small cross at
  some components' centres; these footprints don't.
- **Layer names:** the dielectric is `dielectric_1` (`dielectric1` in the original), and the
  original's empty `keep-out_layer`, `route_tool_path`, `dimensions` and `mechanical_17` are
  not exported.
- **Pin rotations** in the component layers: R and C pads are drawn unrotated in these
  footprints, so their toeprint rotations follow the component's, where the original's pads
  were drawn rotated.
- **Designator text** is Altium's default size and place, so the silkscreen strokes differ.
- **DRC** finds three things the original's design has too: two "un-routed net" hits on the
  two vias with no net, and one silk-to-mask clearance.
- **Schematic:** the original's schematic was never published, so this sheet is new: the
  connectivity matches the board's nets; the symbols are simple boxes and plates.

## varied/

A small library of a few different parts, for the library importer.

| File | What it is |
|---|---|
| `varied.SchLib` | `OPAMP-DUAL`, a three-part symbol (A: pins 1-3, B: pins 5-7, power: pins 4 and 8, typed input, output and power); `SHIFT-REG-8`, one part with 16 typed pins; `HDR-2X5`, a 2 x 5 connector |
| `varied.PcbLib` | `SOIC-8_3.9x4.9mm_P1.27mm`, `SOIC-16_3.9x9.9mm_P1.27mm` and `PinHeader_2x05_P2.54mm` (plated through holes of 1.0 mm in 1.7 mm pads, pin 1 square), each with its STEP model embedded |
| `varied.LibPkg`, `varied.IntLib` | The integrated library package, and it compiled by Altium |
| `models/*.step` | The three models as written by `mkstep.py` |

## Paths inside the files

Altium writes the authoring machine's absolute paths into its binary files (for instance a
board's `FILENAME=` and DRC report path, the 2D configuration file, and an IntLib's source
library paths). They name the build account's folders (`C:\Users\claude-ci\altfx\...`), and
mean nothing on any other machine.
