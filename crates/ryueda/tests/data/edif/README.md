# EDIF fixtures

Written for ryueda's tests (ryueda 11.E) and licensed as the rest of this
repository is (Apache-2.0), by hand in the shapes OrCAD Capture's
cap2edif writes. None was written by Capture:

- `capture-small.edf`: two pages, a two-section op-amp with hidden power
  pins, supply ports, a net on both pages, an empty net, a junction, a
  mirrored part, a title block, a De Morgan view.
- `capture-hier.edf`: a block with its own page, and a block whose page
  isn't in the file (as Clay R6's export leaves its blocks).
- `capture-array.edf` (ryueda 22.C, #1535): written by hand from the
  EDIF 2 0 0 grammar. A part cell with two array ports (`D[0:7]`,
  `Q[0:7]`), its members on nets and in a `netBundle`, a block with an
  array port whose member its page and the parent join, and one
  reference past an array's size.

The one licensed Capture export (Clay R6) is fetched and pinned
(`tests/import/pinned.txt`), never committed.
