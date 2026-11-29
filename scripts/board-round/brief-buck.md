You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds one circuit, a buck
converter (a TPS54331 stepping +5V down to +3V3 at up to 3 A, with its
input and output capacitors, the inductor L1, the catch diode D1, the
boot capacitor C7, the feedback divider R7 to R9, the compensation
parts, the enable jumper J5, the output connector J4 and a test point),
already entered as the design `supply`, with its parts, their
connections, their footprints, and the net class `power` holding +5V,
+3V3, GND and the switch node PH.

Your task: lay out its printed circuit board so a fabricator could make
it, as a person laying out a switching supply would. Make a four-layer
board on JLCPCB's four-layer preset (`jlc-4l`) for the design. Put a
ground plane over the whole of the inner layer `in1`, and pour copper on
an outer layer for +5V, for the switch node PH and for +3V3 where their
parts sit, keeping the switching loop (input capacitors, U1, D1, L1)
small. Give the `power` class a track width and clearance of its own,
fit for 3 A, in the board's rules. Place the feedback divider (R8, R9)
and the boot capacitor C7 by constraint near the pins of U1 they serve,
and the output connector J4 at an edge of the board. Place every part,
route every net with tracks, vias and pours, until `ryueda board drc`
finds nothing, without waiving any finding. Then export the fabrication
package into the folder `fab` in the project. Keep the board small. Do
not change the circuit (its parts, nets, classes or footprints): only
the board.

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
