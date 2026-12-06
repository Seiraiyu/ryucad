You are working with two command-line CAD tools driven by agents:
`ryueda` (electronics) and `ryucad` (mechanical). There are two projects.

The ryueda project, {{PROJECT}}, holds a small 3.3 V buck supply (a
TPS54331 regulator U1, inductor L1, diode D1, capacitors, the 3.3 V
output header J4, the enable jumper J5 and test point TP3). Its board,
`buck`, is laid out, routed and clean, and every part has a 3D model and
a height.

The ryucad project, {{ENCLOSURE}}, holds the board's enclosure: the
assembly `enclosure` places a base, a lid and the part `blank`, as
instance `board`. The blank is the board's shape as the enclosure wants
it: its outline, a notch, four mounting holes. On its top face, its
sketch `lid` marks where a boss on the lid comes down over the board.
Parts under that sketch must be no taller than 2 mm.

Your task: make the board fit the enclosure. Take the board's shape from
the blank's top face, with the `lid` sketch as a keepout for parts over
2 mm, and apply it to the board `buck`. Then move, re-route or otherwise
change what no longer fits until `ryueda board drc` finds nothing,
without waiving any finding. Do not change the circuit (its parts,
nets, classes or footprints): only the board. Export the fabrication
package and the board's IPC-2581 into the folder `fab` in the ryueda
project. Write the board's mechanical description (its PCBA) into the
folder `pcba` in the ryueda project. Import it into the ryucad project,
and put it in the enclosure where the blank stands, in the blank's
place. Finally, show that nothing in the enclosure interferes.

Start with `ryueda --help` and `ryucad --help`, and each command's
`--help` as you need it. Run ryueda's commands in {{PROJECT}} and
ryucad's in {{ENCLOSURE}}. Use `ryueda` and `ryucad` as they are on your
PATH. Never run another binary, never edit either project's files by
hand, and never read either tool's source code. You may render the
board (`ryueda board render`) and the enclosure (`ryucad render`) to PNG
and look at the pictures.

When you finish, write `{{NOTES}}`: a short account in plain prose of
what you did and why, what got in your way (a command, a message, a
refusal, a finding you couldn't understand or clear, something you had
to guess or couldn't say), and what you would want either interface to
do differently. Be specific: quote commands and messages.
