You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project, {{PROJECT}}, is empty.

A team is moving a small board from Altium Designer to ryueda: gbpp, a
battery board by marshallh (a charger U2, a boost converter U1 with its
inductor L1, a P-channel MOSFET Q1, an LED D1, capacitors, resistors,
headers and two plugs). Its Altium project (`gbpp.PrjPcb` with its
schematic and board), with the Gerbers its designer made from it (in
the folder `gerber`), is in {{SOURCE}}. Leave that folder as it is.

Your task, in order:

1. Import the Altium project into the ryueda project.
2. Check the import against its source, and compare the imported board
   with the designer's Gerbers as well as you can. Say in your notes how
   you compared them and what you found.
3. Before changing anything, export the imported board's fabrication
   package into the folder `fab-imported` in the project.
4. Make the one change the team asked for: C8 (1 µF, now a 0603)
   becomes an 0805, the package the 10 µF capacitors already use. Then
   repair the board around it: place it and route its connections again
   with the commands that route by intent (route and the like), never by
   giving a track's points yourself.
5. Bring the board to where `ryueda board drc` finds no error. A finding
   the import says the Altium project itself carried may stay, waived
   as the source's; any other must be fixed, not waived. A design rule
   may change only to what the source project's own rules say. Warnings
   may stay; say why in your notes.
6. Export the fabrication package into the folder `fab` in the project.

Change nothing else in the circuit: no other part, net, rail or class.

Start with `ryueda --help`, and each command's `--help` as you need it.
Run every command in this folder: {{PROJECT}}. Use `ryueda` as it is on
your PATH. Never run another binary on the project, never edit the
project's files by hand, and never read ryueda's source code. You may
read the source folder's files, render the board to PNG (`ryueda board
render`, any layer) and look at the pictures.

When you finish, write `{{NOTES}}`: a short account in plain prose of
what you did and why, what got in your way (a command, a message, a
refusal, a finding you couldn't understand or clear, something you had
to guess or couldn't say), how the import compared with its source, and
what you would want the interface to do differently. Be specific: quote
commands and messages.
