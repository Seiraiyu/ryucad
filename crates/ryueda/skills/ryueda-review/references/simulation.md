# Simulation: SPICE testbenches, signal and power integrity

## Models on parts

A testbench simulates the design's own parts, so each part needs a model: a built-in one, or a SPICE model file.

```sh run=divider
ryueda libcomp sim set myparts_r --builtin r --param r=10k
ryueda libcomp show myparts_r
```

`libcomp sim set --help` lists the built-in models and how a model file's nodes map to pins (`--pins`).

## A testbench

`sim create NAME --design D --ground NET --ops '[…]'` writes a testbench. Its ops add:

- **Sources.** `{"op":"add","source":ID,"kind":"v"|"i","at":[NET,NET],"wave":…}` (DC, pulse, sine…).
- **Loads.** `{"op":"add","load":ID,"kind":"r"|"c"|"l","at":[NET,NET],"value":"1 nF"}`.
- **Analyses.** `{"op":"add","analysis":ID,"kind":"op"|"dc"|"ac"|"tran",…}`.
- **Probes.** `{"op":"add","probe":ID,"net":NET}`.
- **Measures.** `{"op":"add","measure":ID,"of":PROBE,"what":"value_at",…,"limits":{"min":…,"max":…}}`, which pass or fail.

```sh run=divider
ryueda libcomp sim set myparts_r --builtin r --param r=10k
ryueda sim create RC --design d --ground rail:gnd --id rc --ops '[{"op":"add","source":"vin","kind":"v","at":["rail:vin","rail:gnd"],"wave":{"pulse":["0","5 V","0","1 ns","1 ns","1 s","2 s"]}},{"op":"add","load":"cl","kind":"c","at":["out","rail:gnd"],"value":"1 nF"},{"op":"add","analysis":"tran","kind":"tran","stop":"50 us","max_step":"100 ns"},{"op":"add","probe":"out","net":"out"},{"op":"add","measure":"final","of":"out","what":"value_at","analysis":"tran","at":"50 us","unit":"V","limits":{"min":2.45,"max":2.55}}]'
ryueda sim run rc
ryueda sim list
```

`sim run` answers each analysis's probes and each measure's `verdict` (`pass` or `fail`), and `passed` for the whole testbench. `sim create --help` gives every op's fields. With `erc configure --check-sims true`, `check` runs every testbench, and a failing measure is `sim_measure`.

`sim run ID --suggest` adds, to each failing `rise_time`, `fall_time`, `delay` or `settling` measure, a `suggest`: the one resistor (else capacitor) on its net and the nearest E24 value that passes, found by re-running the testbench, so its `measured` is a real run's. A transient's `"stop": "auto"` with `"max"` stops once its measures have values and its probes have settled (`stopped`, `stopped_at`), and warns `sim_unsettled` when `max` comes first. A net only parts left out of the circuit hold is tied to ground by 1 GΩ and warned `sim_net_tied`.

- **Nodes of its own.** `{"op":"add","node":ID}` declares a node the design doesn't have, written `node:ID` wherever a net is taken (never `ground`), for a fixture: a driver behind its resistance, a filter on a probe. At least two sources or loads must touch it.

```sh run=divider
ryueda sim create Driver --design d --ground rail:gnd --id drv --ops '[{"op":"add","node":"drv"},{"op":"add","source":"vdrv","kind":"v","at":["node:drv","rail:gnd"],"dc":"5 V"},{"op":"add","load":"rdrv","kind":"r","at":["node:drv","out"],"value":"1k"},{"op":"add","analysis":"op","kind":"op"},{"op":"add","probe":"out","net":"out"}]'
ryueda sim run drv
```

`ryueda sim nets d` lists the design's nets as a testbench writes them, with which is ground and the parts a testbench leaves out on each.

## Signal integrity (SI)

```sh run=divider
ryueda board edit main --stackup '{"layers":[{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":1530000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000}]}'
ryueda board si channel add main --net out --from R1/2 --to R2/1 --id out
ryueda board si run main --out si
```

SI needs the dielectrics' εr (`er_ppm`) in the board's stackup; without it a run is refused (`si_network_invalid`). A channel is a net from a driver pad to a receiver pad. `board si run` models it from the stackup and the routing, writes its results (with Touchstone files) under `--out`, and answers `passed`. `board drc main --si` lists SI findings beside DRC's.

A channel may name its driver (16.G): `--drive '{"impedance":"25 ohm","rise":"500 ps","swing":"3.3 V","low":"0 V"}'` (`low` 0 V without), a linear single-ended source at `from` whose impedance closes that end. The run then answers `far`: the far end's settled `top_v` and `base_v` (from DC), `peak_v`, `ringback_v`, `flight_ps` (its 50 % point after the driver's), `slope_v_per_ns` (10 to 90 %), `t10_ps` and `t90_ps`. Limits judged on it, each needing the drive:

- `overshoot_max_ppm` and `undershoot_max_ppm` (millionths of the far end's settled step, up to 10,000,000): `si_overshoot`, `si_undershoot`.
- `top_min_ppm` and `base_max_ppm` (millionths of the drive's swing): `si_signal_top`, `si_signal_base`.
- `flight_max` (a time) and `slope_min_v_per_ns` (a number): `si_flight_time`, `si_slope`; a far end that never reaches half way gives them with `reason: "no_edge"`.

```sh run=divider
ryueda board si channel edit main out --drive '{"impedance":"25 ohm","rise":"500 ps","swing":"3.3 V"}' --limits '{"top_min_ppm":400000,"flight_max":"2 ns","slope_min_v_per_ns":"0.5"}'
ryueda board si run main --channel out
```

## Power integrity (PI)

```sh run=divider
ryueda board rules set main pi.sources=R1/1 "pi.loads=R3/1=100 mA"
ryueda board pi run main --out pi
```

`pi.sources` are where power enters, and `pi.loads` the pads that draw current (`REF/PAD=CURRENT`). `board pi run` solves the copper's voltage drop and heating against `pi.drop_max` and `pi.rise_max`, and answers each rail with `passed`.
