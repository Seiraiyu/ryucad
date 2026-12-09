# Test models

The STEP models of ryueda's and ryucad's PCBA tests (ryueda 9.B, design
1037): `box_1x2x3.step` (1 × 2 × 3 mm, its corner at the origin),
`box_2x2x1.step` and `cyl_5x10.step` (radius 2.5 mm, 10 mm high, its axis
+z from the origin). They were built with ryukei and written by ryustep,
as AP214 in millimetres, by `crates/ryucad/tests/pcba_models.rs`
(`UPDATE_MODELS=1 cargo test -p ryucad --test pcba_models`), which also
checks them. Written for these tests (question 1401): Apache-2.0 like the
rest of the repository. No KiCad model is committed.

The `body_*.step` boxes (ryueda 9.D) are the buck's parts' bodies for the
enclosure round: one per footprint, sized to the part and kept inside its
courtyard, their corner at the origin (the footprint's model offset
centres them). `crates/ryueda/tests/support/buck_bodies.rs` names them.
