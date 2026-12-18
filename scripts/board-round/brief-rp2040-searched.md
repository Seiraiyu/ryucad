You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds one circuit, a small
RP2040 board after the Raspberry Pi Pico (an RP2040 microcontroller U3,
its QSPI flash U1, a 12 MHz crystal Y1, an LDO regulator U2, a USB-C
receptacle J2 and a micro-B J6 on the same USB lines, 27 Ω series
resistors R5 and R6 on USB D+ and D-, decoupling capacitors, two
buttons, two LEDs, solder jumpers, two 20-pin headers J3 and J4, a debug
header J5, a TC2030 Tag-Connect footprint J11 on the same debug lines,
and test pads), entered as the design `pico`, with its parts,
connections and footprints. USB D+ and D- are a differential pair at
90 Ω on both sides of R5 and R6, and the six QSPI nets are in the net
class `qspi`.

Its board, `pico`, is placed but not routed: four layers on JLCPCB's
four-layer preset (`jlc-4l`), 52 by 22 mm, every part placed, a ground
plane over the whole of the inner layer `in1`, a +3V3 pour on `in2`, and
a rule matching the `qspi` class's six nets in length to within 1 mm. It
has no tracks and no vias. The flash U1 is on the bottom. J11 is on the
bottom too, between the flash and the RP2040's QSPI pins, where a
programming cable's probe must reach; its legs and alignment holes go
through the board.

Your task: route the board so a fabricator could make it, as a person
routing such a board would. Take the plane nets' pads to their planes
through vias. Route USB D+ and D- as a 90 Ω differential pair on the top
layer, over the `in1` plane, from J2 through R5 and R6 to the RP2040.
Keep the crystal's nets short. Route every net with the commands that
route by intent, never by giving a track's points yourself, until
`ryueda board drc` finds nothing, without waiving any finding. ryueda has
commands for this: `board fanout` takes pads to their planes through
vias; `board route` searches round obstacles and across layers when the
way you asked is blocked, and `--candidates` shows you several legal
routes before you choose; `board find-site` finds legal places for vias,
designators and parts; `board pair` and `board tune` route pairs and
match lengths; `board near`, `board describe` and `board ratsnest` tell
you what is where. You may move a part where routing needs it, but not
J11, J2, J3 or J4. You may set the board's `fanout` rules; leave its
other rules, its outline, stackup and pours as they are. Then export the
fabrication package into the folder `fab` in the project. Do not change
the circuit (its parts, nets, classes, pairs or footprints): only the
board.

Start with `ryueda --help`, and each command's `--help` as you need it.
Run every command in this folder: {{PROJECT}}. Use `ryueda` as it is on
your PATH. Never run another binary, never edit the project's files by
hand, and never read ryueda's source code. You may render the board to
PNG (`ryueda board render`, any layer) and look at the pictures.

When you finish, write `{{NOTES}}`: a short account in plain prose of
how you routed the board and why, what got in your way (a command, a
message, a refusal, a finding you couldn't understand or clear, something
you had to guess or couldn't say), which commands helped and which you
didn't trust, and what you would want the interface to do differently.
Be specific: quote commands and messages.
