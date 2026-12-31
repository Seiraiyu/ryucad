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
- **A cylindrical or conical face's connector is not at the face's end.** It is
  on the face's axis, at the point nearest the part's origin (the foot of the
  origin on the axis), wherever along the axis the face starts. A `revolute`
  or `fastened` mate on such faces lines the two parts' origins up along the
  axis, with no warning.
  - To put it at the face's end, give the end's place along the axis as the
    offset's third value. Example: a bore of radius 6 mm along x that starts at
    x = -30 mm, 6 mm off the origin in y, has its connector at (0, 6, 0). A
    30 mm shaft whose side starts at x = -40 mm in its own part has its at
    (0, 0, 0). Mated plainly, the shaft's origin lands at x = 0, 10 mm short of
    where the two ends meet. With `--a-offset '{"origin": ["0", "0", "-30 mm"]}'`
    and `--b-offset '{"origin": ["0", "0", "-40 mm"]}'` they meet, and the
    shaft's origin is at x = 10 mm.
  - The offset runs along the face's own axis, `surface.frame.z` in `inspect`;
    where that points the other way, change the sign.
  - Or name the circular edge at the face's end instead: its connector is at
    the circle's centre.
  - To see where the connectors are, read the mate's `mate.frames` in `ryucad
    rebuild <assembly>`: both frames in the assembly as solved, offsets
    included, `origin_m` in metres.
- A connector without the assembly's name in front is refused with
  `invalid_param` ("a connector is on an occurrence of the assembly").
