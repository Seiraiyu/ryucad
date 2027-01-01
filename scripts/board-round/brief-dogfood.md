You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds one small circuit
that drives two 5 V outputs from a 3.3 V microcontroller: a 20-pin
microcontroller U1, a quad buffer U2 that shifts its two outputs up to
5 V, a 3.3 V regulator U3, a Tag-Connect programming header J1, a
four-pin output connector J2 which also brings 5 V in, series resistors
R2 and R3 on the outputs, a boot resistor R1 and seven capacitors. It is
already entered as the design `lights`, with its parts, connections and
footprints.

Your task: lay out its printed circuit board so a fabricator could make
it, as a person laying out such a board would. Make a four-layer board
on JLCPCB's four-layer preset (`jlc-4l`) for the design, about 42 by 30
mm, with J2 at one short edge and J1 where a programming cable can
reach it. Put a ground plane over the whole of the inner layer `in1`,
and split the inner layer `in2` between the 5 V and the 3.3 V rails.
Place each capacitor by the pin it serves. Give power and ground wider
tracks or pours, and enough vias. Keep every part's designator where a
person can read it, on no pad and no via. Route every net, until
`ryueda board drc` finds nothing, without waiving any finding, and
`ryueda board lint` scores 80 or more. Then export the fabrication
package into the folder `fab` in the project. Do not change the circuit
(its parts, nets or footprints): only the board.

Start with `ryueda --help` and `ryueda docs`, and each command's
`--help` as you need it. Run every command in this folder: {{PROJECT}}.
Use `ryueda` as it is on your PATH. Never run another binary, never edit
the project's files by hand, and never read ryueda's source code. You
may render the board to PNG (`ryueda board render`, any layer) and look
at the pictures.

When you finish, write `{{NOTES}}`: a short account in plain prose of
how you laid the board out and why, what got in your way (a command, a
message, a refusal, a finding you couldn't understand or clear, something
you had to guess or couldn't say), and what you would want the interface
to do differently. Be specific: quote commands and messages.
