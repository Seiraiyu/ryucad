# Mates

A mate joins two connectors: an entity of an occurrence, written
`<assembly>/<instance>/<solid>/<name>` (the assembly first), or an
occurrence's own frame `<assembly>/<instance>`.

A shaft in a housing's bore, free to turn and slide (cylindrical):

```sh run=empty
ryucad init --unit mm
ryucad part create housing
ryucad feature add housing box --id flange --param x=80 --param y=80 --param z=10 --origin=-40,-40,0
ryucad feature add housing cylinder --id boss --radius 25 --param height=30 --origin 0,0,10 --operation join --target flange
ryucad feature add housing hole --id bore --coaxial housing/flange/9567bf784a42365748cb14eb3559d858 --diameter 30 --depth through_all --reverse
ryucad part create shaft
ryucad feature add shaft cylinder --id rod --radius 14.9 --param height=80
ryucad part create --assembly drive
ryucad feature add drive instance --id h --of housing --fixed
ryucad feature add drive instance --id s --of shaft --origin 0,0,-20
ryucad feature add drive mate --id spin --form cylindrical --a drive/h/flange/8b0805ec5396964b824948b166c8d8db --b drive/s/rod/01a790c66fc64facf41a28a637cb811f
ryucad assembly solve drive
```

- The connectors' names come from `ryucad inspect housing` and `ryucad inspect
  shaft`: the bore's cylindrical face (radius 0.015) and the rod's. `ryucad
  inspect drive` only sums up what is where (`occurrences`, and each part once in `parts`); `ryucad inspect drive h` gives
  one instance's faces, edges and vertices.
- Forms: `fastened`, `revolute`, `slider`, `cylindrical`, `planar`, `ball`.
  `--a-offset` and `--b-offset` shift a connector, and `--angle-min`… set
  stops.
- A connector without the assembly's name in front is refused with
  `invalid_param` ("a connector is on an occurrence of the assembly").
