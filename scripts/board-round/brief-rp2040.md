You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds one circuit, a small
RP2040 board after the Raspberry Pi Pico (an RP2040 microcontroller, its
QSPI flash U1, a 12 MHz crystal Y1, an LDO regulator U2, a USB-C
receptacle J2 and a micro-B J6 on the same USB lines, 27 Ω series
resistors R5 and R6 on USB D+ and D-, decoupling capacitors, two
buttons, two LEDs, solder jumpers, two 20-pin headers J3 and J4, a
debug header and test pads), already entered as the design `pico`, with
its parts, connections and footprints. USB D+ and D- are a differential
pair at 90 Ω on both sides of R5 and R6, and the six QSPI nets are in
the net class `qspi`.

Your task: lay out its printed circuit board so a fabricator could make
it, as a person laying out such a board would. Make a four-layer board
on JLCPCB's four-layer preset (`jlc-4l`) for the design, about 52 by 22
mm, the headers J3 and J4 along its two long edges and J2 at one short
edge. Put a ground plane over the whole of the inner layer `in1` and a
+3V3 pour on `in2`. Route USB D+ and D- as a 90 Ω differential pair on
the top layer, over the `in1` plane, from J2 through R5 and R6 to the
RP2040. Match the `qspi` class's six nets in length to within 1 mm by a
rule on the board. Keep the crystal's nets short. Place the decoupling
capacitors by constraint near the RP2040 and flash pins they serve.
Route every net with the commands that route by intent (route, pair,
tune and the like), never by giving a track's points yourself, until
`ryueda board drc` finds nothing, without waiving any finding. Then
export the fabrication package into the folder `fab` in the project. Do
not change the circuit (its parts, nets, classes, pairs or footprints):
only the board.

Start with `ryueda --help`, and each command's `--help` as you need it.
Run every command in this folder: {{PROJECT}}. Use `ryueda` as it is on
your PATH. Never run another binary, never edit the project's files by
hand, and never read ryueda's source code. You may render the board to
PNG (`ryueda board render`, any layer) and look at the pictures.

When you finish, write `{{NOTES}}`: a short account in plain prose of
how you laid the board out and why, what got in your way (a command, a
message, a refusal, a finding you couldn't understand or clear, something
you had to guess or couldn't say), and what you would want the interface
to do differently. Be specific: quote commands and messages.
