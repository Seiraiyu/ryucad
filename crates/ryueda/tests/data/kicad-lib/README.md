# A KiCad-format library for parts made in one call (#1593)

Every file here was written for ryueda's tests, in the formats KiCad 9
writes; none is copied from KiCad's libraries, which are never committed.
The files take KiCad's library and footprint names only so that the
package table (`ryueda_parts::package`) and `kicadlib::Libraries` find
them as they would an install. The folder is laid out as one:
`symbols/`, `footprints/`, `3dmodels/`.

- `symbols/Ryu_Parts.kicad_sym`: `TPS7A20xxPDBV`, a regulator family
  name (KiCad's lowercase `x` stands for any one character) that
  `TPS7A2033PDBVR` matches; and `LMV358`, two amplifier units with the
  supplies in unit 0, which every unit has.
- `footprints/`: `Package_TO_SOT_SMD.pretty/SOT-23-5` and
  `Capacitor_SMD.pretty/C_0402_1005Metric`, each naming its model under
  `${KICAD9_3DMODEL_DIR}`.
- `3dmodels/`: the smallest STEP files that parse, one per footprint.
