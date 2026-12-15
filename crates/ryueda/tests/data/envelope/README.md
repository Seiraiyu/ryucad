# Envelopes ryucad writes

`plate.envelope.json` is the enclosure plate's envelope (ryueda 9.C): a
32 × 26 × 1.6 mm plate with four ⌀3.2 holes 3.5 mm in from its corners, a
3 × 6 mm notch in its left edge, one corner rounded 2 mm, and a 6 × 4 mm
keepout sketch on top for parts over 2 mm. Since ryueda 20.A it carries
`thickness_nm` (1.6 mm, format 2): the plate is a slab.

ryucad writes it, not by hand: its `envelope` golden section
(`crates/ryucad/tests/determinism.rs`) writes this file under
`UPDATE_GOLDEN=1` and fails when it is stale otherwise. The version and
project ID are fixed (`0.0.0`, zeros).

    UPDATE_GOLDEN=1 cargo test -p ryucad --test determinism section::envelope

`enclosure.envelope.json` is the envelope the enclosure round (ryueda
9.D) took from the blank of ryucad's corpus project `enclosure`, as the
round wrote it. ryucad's corpus test `the_enclosures_envelope_is_current`
holds it current against the committed project, and ryueda's
`enclosure_board.rs` replays the round's board on it.
Its `format` and `thickness_nm` were added by hand in ryueda 20.A, to
match what ryucad writes for the blank now; `the_enclosures_envelope_is_current`
holds that.
