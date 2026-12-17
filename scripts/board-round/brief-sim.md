You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds one circuit, a
sensor breakout (a BME280 sensor and its decoupling capacitor, an LDO
regulator and its two capacitors, two I2C pull-up resistors and a 4-pin
header to the host), already entered as the design `board`. Its parts
are ready to simulate: SPICE models of the sensor's and the host's I2C
pins are in the project's library and bound to their components, the
resistors and capacitors simulate as what their values say, and the LDO
is left out of simulations. There is no testbench yet.

Your task: find out whether the I2C bus's lines rise fast enough, and
make them. Write a testbench of the bus that simulates one rising edge
of SDA and SCL: both lines held low by an open-drain driver, then let
go, each pulled up to the 3.3 V supply by its pull-up. Measure each
line's rise time and hold it to the limit below, so a run passes or
fails on it. Run it. If the lines rise too slowly, choose pull-up
resistors that make them pass (the project's library may already have
what you need; if it hasn't, add it), and run the testbench again until
it passes. Change nothing in the circuit but the pull-ups.

Two facts the project doesn't hold:

- The bus's wiring (the board's traces and the cable to the host) adds
  100 pF of capacitance to ground on each line, beside what the pins'
  models add.
- The bus runs in I2C standard mode: a line's rise time, from 30 % to
  70 % of the supply, may be at most 1000 ns.

Start with `ryueda --help`, and each command's `--help` as you need it.
Run every command in this folder: {{PROJECT}}. Use `ryueda` as it is on
your PATH. Never run another binary, never edit the project's files by
hand, and never read ryueda's source code. You may write the run's
files (waveforms and plots) and look at the pictures. When the testbench
passes, write its last run's files into the folder `runs` in the
project.

When you finish, write `{{NOTES}}`: a short account in plain prose of
what your testbench models and why (the supply, the driver letting go,
the capacitance, the measures and their limits), the rise times you
measured before and after, the pull-ups you chose and why, what got in
your way (a command, a message, a refusal, a finding you couldn't
understand or clear, something you had to guess or couldn't say), and
what you would want the interface to do differently. Be specific: quote
commands and messages.
