# The Altium fixture project

`gen.PrjPcb`, `top.SchDoc`, `chan.SchDoc` and `gen.PcbDoc` are written by
ryueda's own test writer (`tests/support/altium_project.rs`, ryueda 11.D),
not by Altium: no third-party Altium file is committed. Two channels of a
child sheet, three resistors in series each, chained from `+3V3` to `GND`,
and a board placing them with tracks, a via, a GND plane and pour, rules
and an embedded model (`tests/data/models/box_1x2x3.step`).

After a deliberate change to the writer:

    cargo test -p ryueda --test import_altium write_the_fixture -- --ignored

and review the diff; `the_fixture_is_the_generators` fails until then.
