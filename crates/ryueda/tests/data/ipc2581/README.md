# IPC-2581 fixtures

Written for ryueda's tests (ryueda 11.E) and licensed as the rest of this
repository is (Apache-2.0). None was written by another tool:

- `allegro-small.xml`: hand-written in the shapes Allegro 17.x writes
  (inch units, PinRef'd pin pads, VIA sets and DRILL holes, a mirrored
  part, a teardrop, a pour, a stackup with specs).
- `capture-small.xml`: `../edif/capture-small.edf`'s board, its parts
  placed, written by a script for `import design --pcb`.

The real files ryueda is checked against are fetched and pinned
(`tests/import/pinned.txt`), never committed.
