# JLC's bottom-side rotation probe (ryueda 20.A, #999)

`bottom-probe/` is a 40 × 30 mm two-layer board on `jlc-2l` with eight
AP2112K-3.3 regulators in SOT-23-5 (LCSC C51118, AP2112K-3.3TRG1 by
Diodes, checked on LCSC's product page on 2026-12-15):

| Part | Side | Rotation | At (mm) |
|---|---|---|---|
| U1–U4 | top | 0, 90, 180, 270 | (8, 20), (16, 20), (24, 20), (32, 20) |
| U5–U8 | bottom | 0, 90, 180, 270 | (8, 8), (16, 8), (24, 8), (32, 8) |

Each part's silk (its side's) carries its designator and angle, 5 mm
outside its row, and a 0.5 mm dot just beyond pin 1's pad, so JLC's
viewer can be checked against the copper: the part's body is right when
its pin 1 lies on the pad beside the dot.

`the_bottom_probe_is_bit_exact` (`crates/ryueda/tests/determinism.rs`)
writes these files under `UPDATE_GOLDEN=1` and holds them otherwise:
the Gerbers (no drills: the probe has no holes), JLC's BOM
(`probe-bom-jlc.csv`) and CPL (`probe-pos-jlc.csv`). Never by hand.

    UPDATE_GOLDEN=1 cargo test -p ryueda --test determinism the_bottom_probe

To check JLC's viewer: zip the Gerbers (`zip probe-gerbers.zip *.g*` in
`bottom-probe/`), upload the zip on JLC's PCB quote with PCB Assembly on
and both sides assembled, then the BOM and CPL at the assembly step, and
look at the component placement step's top and bottom views. Nothing is
ever ordered. The owner logs the browser in; no agent holds JLC
credentials.

`polar-probe/` is ryueda 20.A's second probe, made after the first showed
that JLC's SOT-23-5 model needs a turn of its own: a 40 × 56 mm two-layer
board with eight red LEDs in 0603 (LCSC C2286, KT-0603R, pad 1 the
cathode on the left) and eight NE555DR in SOIC-8 (LCSC C7593), both in
stock at JLC on 2026-12-15, four of each on top and four on the bottom
at 0, 90, 180 and 270, labelled and dotted the same way.
`the_polar_probe_is_bit_exact` writes them under `UPDATE_GOLDEN=1`
(file names `polar-*`).
