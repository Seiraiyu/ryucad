# EDIF fixtures

Written for ryueda's tests (ryueda 11.E) and licensed as the rest of this
repository is (Apache-2.0), by hand in the shapes OrCAD Capture's
cap2edif writes. None was written by Capture:

- `capture-small.edf`: two pages, a two-section op-amp with hidden power
  pins, supply ports, a net on both pages, an empty net, a junction, a
  mirrored part, a title block, a De Morgan view.
- `capture-hier.edf`: a block with its own page, and a block whose page
  isn't in the file (as Clay R6's export leaves its blocks).

The one licensed Capture export (Clay R6) is fetched and pinned
(`tests/import/pinned.txt`), never committed.
