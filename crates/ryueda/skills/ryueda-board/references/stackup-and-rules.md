# Stackup and rules: presets, layers, clearances, classes

## Presets

A fab preset is a fab's stackup and capabilities: the smallest track, gap, drill and annular ring it makes. `jlc-2l` is the default, and `jlc-4l` is four layers.

```sh run=divider
ryueda preset list
ryueda preset show jlc-4l
```

A project can keep its own presets in `presets/<id>.json` (`ryueda preset create --help`).

## Layers and stackup

```sh run=divider
ryueda board edit main --layers 4
ryueda board show main
```

- **`--layers N`.** N copper layers with equal FR-4 between them, filling the board's thickness. The inner layers are `in1`, `in2`…
- **`--stackup JSON`.** Exact thicknesses and materials, top to bottom, integers in nanometres. `er_ppm` is εr in millionths; `loss_ppm`, `er_at_hz` and `roughness_nm` matter for signal integrity:

```sh run=divider
ryueda board edit main --stackup '{"layers":[{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":200000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":1065000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":200000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000}]}'
```

Long JSON is easier in a file: `--stackup @stackup.json`, or `-` to read stdin.

## Rules

```sh run=divider
ryueda board rules show main
ryueda board rules set main clearance=0.15mm track_width=0.2mm via=0.3mm,0.6mm
ryueda board rules explain main R1/1
ryueda board rules unset main clearance
```

- **The keys.** Lengths: `clearance`, `track_width`, `via=DRILL,DIAMETER`, `hole_clearance`, `edge_clearance`, `courtyard_clearance`, `placement_grid`. Pours: `pour.clearance`, `pour.min_width`, `pour.thermal_gap`, `pour.thermal_spoke`. Pairs: `pair.gap`, `pair.width`, `pair.uncoupled_max`, `pair.skew_max`, `pair.via_pitch`. Lengths and tuning: `length.min`, `length.max`, `length.match`, `tune.amplitude`, `tune.spacing`. Per layer: `layer.<L>.track_width`, `layer.<L>.pair.gap`, `layer.<L>.pair.width`. Power integrity: `pi.*`. `board rules set --help` has the full list.
- **`rules show`.** Gives each rule with its `source`: the preset, the board, a class, or ryueda's default.
- **`rules explain REF`.** Says which rules apply to a pad, track or net, and why.
- **The fab's limits.** A rule below what the preset can make is refused. Ask the person before you choose another preset.

## Net classes and impedance

A class groups nets that share rules: power nets wider, USB at 90 Ω.

```sh run=divider
ryueda class add Power --id power
ryueda rail edit vin --class power
ryueda board rules set main --class power track_width=0.5mm
```

`length.*` and `layer.*` rules are a class's: give `--class`. A net or rail with an impedance target (`rail edit --impedance "90 Ohm"`, `net edit --impedance`) has its width and gap solved from the stackup. `board rules explain` says when it is.
