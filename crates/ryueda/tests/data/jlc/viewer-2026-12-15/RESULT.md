# JLC's viewer on the bottom probe, 2026-12-15 (ryueda 20.A, #999)

The probe in `../bottom-probe/` (commit eb0350f59) went through JLC's
PCB quote (cart.jlcpcb.com/quote) on 2026-12-15. The owner logged in;
an agent drove the browser. Nothing was ordered. The board took its
default options, with PCB Assembly on: Standard PCBA, "Both Sides".
The BOM and CPL were the probe's `probe-bom-jlc.csv` and
`probe-pos-jlc.csv`, unedited.

- `bom-c51118-shortfall.png`: the BOM matched C51118 (AP2112K-3.3TRG1),
  U1-U4 on top and U5-U8 on the bottom, 40 for 5 boards. It had no
  stock ("40 shortfall"), so JLC would not let it be selected, and with
  no selected bottom part it offered only "Assemble top side only".
- `bom.png`: so in JLC's part search, for this quote only, the row took
  C82942 (ME6211C33M5G-N), another SOT-23-5 LDO, which was in stock. The
  files stay C51118. The viewer draws the model of the selected part, so
  what follows is C82942's SOT-23-5 model.
- `top.png` and `bottom.png`: the Component Placements step, 2D, as
  drawn. Magenta is JLC's pin-1 mark on the part, and the grey dot is the
  body's pin-1 dot. White is the probe's silk dot just beyond pad 1.

The bottom view looks from below (mirrored in x: U8 on the left). JLC
draws the bottom copper (and the quote page's bottom preview too)
shifted up about 12 mm, at the top row's height. The pattern of each
group of pads is still right (the probe's Gerbers have the bottom pads at
y 6.5-9.5 mm, checked from `probe-copper-bottom.gbl`). The silk and the
parts are where the files put them, so the bottom readings below take
pad 1 from the silk dot and from the pattern of the shifted pads, and
both agree.

| Part | Side | Placed | Viewer draws pin 1 on pad 1? | Angle needed |
|---|---|---|---|---|
| U1 | top | 0 | no (pin 1 bottom-left, rows of leads across the pad columns) | 270 |
| U2 | top | 90 | no (pin 1 bottom-right, pad 1 bottom-left) | 0 |
| U3 | top | 180 | no (pin 1 top-right, pad 1 bottom-right) | 90 |
| U4 | top | 270 | no (pin 1 top-left, pad 1 top-right) | 180 |
| U5 | bottom | 0 | no (pin 1 lower-left in the view, pad 1 upper-left) | 270 |
| U6 | bottom | 90 | no (pin 1 lower-right, pad 1 upper-right) | 180 |
| U7 | bottom | 180 | no (pin 1 upper-right, pad 1 lower-right) | 90 |
| U8 | bottom | 270 | no (pin 1 upper-left, pad 1 lower-left) | 0 |

Top: needed = placed + 270 on all four. That is a package correction
(JLC's SOT-23-5 model at 0 has its three leads along the bottom, pin 1
at the left; ryueda's `sot23_5` at 0 has them down the left side, pin 1
at the top), not a side convention. Bottom: needed = 270 − placed on all
four.

So the top side is not right as placed, which the plan (Task 15 Step 1)
says to raise rather than resolve. With a package correction of 270 the
bottom fits both "−placed, then the correction" (`{mirror: true,
offset_mdeg: 0}` after the correction) and "the correction, then
180 − angle" (`{mirror: true, offset_mdeg: 180_000}` before it). Those
two agree only when the correction is 90 or 270. A package whose model
already matches ryueda's footprint (correction 0) would tell them apart.
