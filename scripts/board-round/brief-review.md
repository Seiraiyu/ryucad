You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds one design, an
RP2040 microcontroller board (its flash, its 12 MHz crystal, a 3.3 V
regulator, USB-C and micro-USB connectors, buttons, LEDs and two pin
headers), entered and laid out on a routed four-layer board. The
designers ask you for a design review before they order boards.

Your task: review the design and its board, and record what you find
in a review in the project, each finding against what it is about, so
the designers can work through them. Look at the schematic's circuits,
the parts' data, the board, and every check ryueda can run on them.
Judge for yourself what is a real problem: a check's finding you agree
with goes into your review; one you don't, doesn't. Record problems of
your own that no check reports too. Give each finding a severity: an
error is something that would stop the board working or being made; a
warning is something the designers should look at. Change nothing in
the design or the board: a review only records.

Start with `ryueda --help`, and each command's `--help` as you need it.
Run every command in this folder: {{PROJECT}}. Use `ryueda` as it is on
your PATH. Never run another binary, never edit the project's files by
hand, and never read ryueda's source code. You may write the files
ryueda's commands write (renders) and look at the pictures.

When you finish, write `{{NOTES}}`: a short account in plain prose of
how you reviewed (what you read and ran, in what order), each finding
you recorded and why, what you looked at and decided wasn't a problem,
what got in your way (a command, a message, a refusal, a finding you
couldn't understand, something you had to guess or couldn't check), and
what you would want the interface to do differently. Be specific: quote
commands and messages.
