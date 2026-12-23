# Lettering

## Raised: a text, extruded and joined

A text is a sketch entity. One `sketch edit` op adds it, and its glyphs are
closed loops, so any extrude takes them. `height` is the cap height. `at`
makes a point the text sits on; `align` (`start`, `center`, `end`) and
`valign` (`baseline`, `middle`, `top`) say how it sits there.

```sh run=card
ryucad init --unit mm
ryucad part create card
ryucad feature add card box --id plate --param x=140 --param y=100 --param z=2
ryucad feature add card sketch --id banner --plane xy --offset 2mm
ryucad sketch edit card banner '[{"op": "add", "type": "text", "id": "t1", "text": "MERRY CHRISTMAS", "height": "7 mm", "at": [70, 80], "align": "center"}]'
ryucad feature add card extrude --id raised --sketch banner --length 0.8 --operation join --target plate
ryucad rebuild card
```

- Glyphs that touch or overlap, inside a letter or between letters, are
  united first, so tight or negative `spacing` never fails with
  `profile_invalid`. Two separate texts that touch each other, or a text
  that touches a line, still do.
- The font defaults to Inter Regular, which is bundled, so no system fonts
  are needed. `"font": "Inter SemiBold"` is the other bundled face. For any
  other font, copy a `.ttf` or `.otf` into `fonts/` and name its path
  (`"font": "fonts/label.ttf"`); the file's hash is recorded with it.
- `"width": "90 mm"` instead of `height` fits the widest line to that
  width. `"\n"` breaks lines, and `line_spacing` spaces them.

## Engraved: cut into the face

The same op with `--operation cut`. `--reverse` sends it down into the
plate from its top face.

```sh run=card
ryucad feature add card sketch --id number --plane xy --offset 2mm
ryucad sketch edit card number '[{"op": "add", "type": "text", "text": "FP-1734 REV A", "height": "3 mm", "at": [135, 5], "align": "end", "font": "Inter SemiBold"}]'
ryucad feature add card extrude --id engraved --sketch number --length 0.4 --operation cut --target plate --reverse
ryucad rebuild card
ryucad check card
```

## Placed by numbers

`sketch get` gives each text's `bounds` (its ink box, in metres, in the
sketch's frame and the model's), `advance` (the widest line's width),
`height`, `lines` and `glyphs`. Use them to centre the text, fit it to a
banner, or check its clearance without a render. `sketch solve` gives the
same for ops it hasn't written, so a height can be tried first:

```sh run=card
ryucad sketch get card banner
ryucad sketch solve card banner '[{"op": "set", "id": "t1", "height": "9 mm"}]'
```

A character the font has no glyph for is refused when the text is written,
with `glyph_missing`. `chars` lists the missing characters:

```sh run=card expect-error=glyph_missing
ryucad sketch edit card banner '[{"op": "set", "id": "t1", "text": "MERRY ☃"}]'
```

Other font errors are `font_missing` (no such bundled font, or no such
file), `font_mismatch` (a project font changed since its hash was
recorded; `ryucad doctor --repair` takes its new bytes), and
`font_unsupported`.
