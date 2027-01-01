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

### Roles, spans, finish and the fab's builds

A copper layer can be a `plane` (with its `nets`) or `mixed`. A dielectric can say `form: core|prepreg`. `spans` lists the vias the board may make, and `finish`, `mask_colour`, `silk_colour` and `thickness_tolerance_ppm` say how it is built. All are optional.

```sh run=divider
ryueda preset stackups jlc-4l
ryueda board stackup main
```

- **A line's reference planes.** Impedance, solved widths, delays and `drc_reference_void` take the nearest plane on each side of a track's layer. Give planes their `role` (`plane` or `mixed`) in the stackup. In a stackup with no such role, a layer with tracks and no pour over half of the board is passed over as a signal layer. `board impedance B --calc --layer in2 --width 0.1mm` names the layers in `references`: check them before you trust a width.
- **`board stackup B`** prints the stackup as a table: each copper layer's weight in ounces, role and plane nets; the total against the preset's thickness; the spans; the fab build it matches (`template`) and those the preset offers (`offered`); each impedance class's solved width per signal layer; and its warnings.
- **`--stackup JSON|template:ID`** on `board stackup` answers the same for a stackup you propose, written nowhere: try a plane layer or a different build before writing it.
- **`board edit B --stackup template:ID`** takes one of the preset's builds.
- **Warnings, never errors:**
  - `board_stackup_unoffered`: the stackup is none of the preset's builds, so the fab may not make it;
  - `stackup_role`: a plane layer carries tracks of another net;
  - `stackup_plane_empty`: a plane net has no pour on its layer.
- **`drc_via_span`** is an error. With `spans`, every via must run between a declared span's layers; without them, the preset says (through only on `jlc-2l` and `jlc-4l`).

## Rules

```sh run=divider
ryueda board rules show main
ryueda board rules set main clearance=0.15mm track_width=0.2mm via=0.3mm,0.6mm
ryueda board rules explain main R1/1
ryueda board rules unset main clearance
```

`board rules show B` answers `floors`, the least each rule may be on the board's preset. `class list --members` lists each class's nets (`<block>/<net>`) and rails (`rail/<id>`); `net edit <block>/<net> --class C` moves one.

- **The keys.** Lengths: `clearance`, `track_width`, `via=DRILL,DIAMETER`, `hole_clearance`, `edge_clearance`, `courtyard_clearance`, `placement_grid`. Pours: `pour.clearance`, `pour.min_width`, `pour.thermal_gap`, `pour.thermal_spoke`. Pairs: `pair.gap`, `pair.width`, `pair.uncoupled_max`, `pair.skew_max`, `pair.via_pitch`. Lengths and tuning: `length.min`, `length.max`, `length.match`, `tune.amplitude`, `tune.spacing`. Per layer: `layer.<L>.track_width`, `layer.<L>.pair.gap`, `layer.<L>.pair.width`. Power integrity: `pi.*`. `board rules set --help` has the full list.
- **Least widths.** `track_width`, `pair.width` and both per layer are the width new tracks are drawn with and the least DRC accepts (`drc_track_width`). A class's come before the board's, a layer's before the plain one, and a paired net's `pair.width` before any `track_width` at the same level. `details.rule` on a finding names the one that applied. A track that must pass narrower for a short way needs `neck=width=0.15mm,length=2mm`: each run of joined narrow tracks may be that narrow for that long, outside pads, and past either it is `drc_neck`. A via or a pad of the net ends a run.
- **`rules show`.** Gives each rule with its `source`: the preset, the board, a class, or ryueda's default.
- **`rules explain REF`.** Says which rules apply to a pad, track, net or hole, and why. A hole (`R1/1#hole`, a pad with a drill, a via's drill) gets its `hole_clearance`, as DRC resolves it per kind. `board near` and `board measure` judge a hole and a keepout by their own clearances too. Both `rules explain` and `board near` say whether a hole is `plated`, and give a plated board hole its `net`. DRC judges a board hole by the unplated clearance even when it is plated, so that is the one shown.
- **The fab's limits.** A rule below what the preset can make is refused. Ask the person before you choose another preset.

## Scoped rules, spacing and severities

A scoped rule applies wherever its query matches: a part, a net, a class, a kind of item, a layer. The highest `--priority` wins, field by field, over classes and the defaults.

```sh run=divider
ryueda board rules kinds
ryueda board rules add main r1 --scope '{"part":"R1"}' --priority 10 clearance=0.15mm
ryueda board rules explain main R1/1
ryueda board rules edit main r1 --priority 11 --unset clearance track_width=0.2mm
ryueda board rules remove main r1
ryueda board rules set main clearance_by.smd_pad/via=0.2mm same_net.smd_pad/via=0.15mm
ryueda board rules severity main silk_overlap=warning
ryueda board rules severity main silk_overlap=default
ryueda board rules set main mask.expansion=0.05mm via_mask=tented silk_to_mask=0.15mm designator_orientation=two
ryueda board rules set main connect.spokes=4 connect.angle=45 plane_clearance=0.3mm plane_neck_min=0.5mm return_path=warning return_stitch_max=2mm
ryueda board rules set main acute_angle_min=75 layer_pairs=top:bottom smd_to_corner=0.2mm smd_neck=80% smd_entry.corners=forbid smd_to_plane_max=1.5mm edge_clearance_by.via=0.4mm
ryueda board rules add main gndpads --scope '{"all":[{"net":"rail:gnd"},{"kind":"pad"}]}' --priority 5 connect.style=solid
```

- **Queries.** JSON: `{"net":"rail:gnd"}` (a net by its ID, not its name: a rail's is `rail:<id>`), `{"class":"power"}`, `{"kind":"via"}` (also `track`, `smd_pad`, `th_pad` (copper on both sides or on inner layers, a plated board hole's ring too), `pad`, `pour`, `plane` (a whole pour), `graphic`), `{"layer":["top"]}`, `{"part":"U1"}`, `{"footprint":"*0603*"}`, combined with `all`, `any` and `not`. A rule applies only where the query is known to match: a lookup that doesn't say what the item is never matches `{"not":{"kind":"via"}}`.
- **A scope that matches nothing.** A rule whose net, pair, part, footprint or room isn't on the board applies to nothing: the warning `rule_scope_empty`, in `board rules add` and `edit`, `board drc` and `check`, naming the net's ID where you gave its name.
- **What a scope can select.** A rule reaches what its setting judges, by anything that object is: a track or via by net, class, kind, layer, room or pour; a pad by its part and footprint too; silk and placement by part, footprint, side, layer or room, never by net. So a `part` scope finds nothing for `track_width` or `via_stub_max` (no track or via is in a part), and `vias_max`, `topology`, `stub_max`, `exposed_max`, `parallel`, `pair`, `impedance_tolerance` and `testpoint_required` judge whole nets: scope those by `net`, `class` or `diff_pair`. `edge_clearance` by `net` or `class` misses copper on no net: set it for the whole board (`board rules set`). Check that a new rule finds what it should: set it too strict once, with `--dry-run`.
- **Rooms and pours follow most settings, not all.** `region`, `touching` and `in_pour` are honoured by what is judged per object: `track_width`, `hole_clearance`, `same_net`, `via_in_pad`, the SMT pad, angle and sliver settings, `return_path`, `creepage`, `via_styles`, `layers_allowed`, `corners`, `testpoint` and more; a room by silk and placement ones too. They do nothing for the whole-net settings above, nor `in_pour` for silk, placement, `mask`, `via_mask` and `paste`; and `clearance`, `clearance_by`, `edge_clearance`, `edge_clearance_by`, `plane_clearance` and `connect` honour a room, but `in_pour` not where a pour is filled. A pour is filled by the rooms its outline is in, and `board drc` judges it by the rooms its fill is in: where the outline touches or crosses a room and the fill doesn't lie in it the same way, the two differ, so the fill may keep a room's gap it needn't, or `board drc` may report a gap the fill didn't keep. Draw the pour's outline inside the room, or clear of it, and they agree. Each such rule gets the warning `rule_scope_unreliable`, naming the settings, in `board rules add`, `board drc`, `check`, `board export` and `release package`. Scope those by `net` or `class` instead, and silk or placement by `part` or `footprint`. `in_pour` means inside a pour of the item's own net.
- **Pair rules.** With `--scope2` a rule sets the clearance between items matching each query exactly (`clearance`, `clearance_by.*` and `same_net.*` only). Without one, a pair takes the larger of its two sides' needs, so single-scope rules only raise.
- **Copper with no net** (an unconnected pad, a plated hole's ring, a graphic) follows clearance rules scoped by layer, kind, part or room, and those over `everything`. A scope by `net`, `class` or `diff_pair` never reaches it, and neither does its `not`.
- **`clearance_by.A/B`.** Clearance by the two items' kinds (`track`, `smd_pad`, `th_pad`, `via`, `pour`, `graphic`), the lesser first: `smd_pad/via`, never `via/smd_pad`.
- **Mask, paste and silk** (16.B; each also a scoped rule's field). `mask.expansion` (a length, negative shrinks), `mask.none` (no opening), `via_mask` (`tented`, `untented`, `plugged`, `filled`; plugged and filled vias are listed in the export's manifest), `paste.margin`, `paste.ratio` (as `-10%`), `paste.none` (to these mask and paste rules a mounting hole's pad, with no copper, is `th_pad`, though `query` and your own rules over `pads` call it `smd_pad`), `mask_sliver_min` (the narrowest mask between openings, `drc_mask_sliver`), `silk_to_mask` (`silk_over_pad`, an error), `silk_to_via` (`silk_over_via`), `silk_to_silk` (`silk_overlap`: two owners' silk, or a designator and the rest of its own part's silk, touching or nearer than it; 0 unless set, and one footprint's own silk pieces are never judged against each other), `silk_to_edge` (`silk_off_board`), `silk_text.height_min` and `silk_text.stroke_min` (`silk_text_small`, an error), `designator_orientation` (`two`, `four`, `any`: `designator_unreadable`). `silk_ref_overlap` still reads as `silk_overlap` through ryueda 0.4, in `--code`, `severity` and waivers.
- **Connections and planes** (16.C; each also a scoped rule's field). `connect.style` (`thermal`, `solid`, `none`), `connect.spokes` (2, 3 or 4: tried and wanted), `connect.spoke` and `connect.gap` (lengths), `connect.angle` (0 or 45). A pad's or via's connection resolves field by field: its footprint pad, a scoped pair rule, a scoped rule on the item, one on the pour, the pour's own `--connect`, the net's class, the board. `{"kind":"plane"}` matches whole pours (a `pour` query matches them too). `plane_clearance` is a plane's clearance to other nets' vias and pads (`rule_kind` `plane_clearance`). `plane_neck_min` (off unless set) makes a plane narrower than it `pour_neck`. `return_path` (`error`, `warning`, `off`; unset: an error on a net with an impedance target, else a warning) and `return_stitch_max` (2 mm) judge `drc_reference_split`.
- **Copper and SMT pads** (16.D; each also a scoped rule's field; all warnings but `drc_layer_pair`). `acute_angle_min` (an angle, 90° unset): a track joint or a pour's drawn corner sharper than it is `copper_acute_angle`; a pour's fill wedges are not judged. `copper_sliver_min` (the preset's least track width unset): merged copper narrower is `copper_sliver`. Track ends touching nothing are `copper_antenna`. `layer_pairs` (`FROM:TO` by commas, unset: any span the preset drills): a via whose span isn't named is `drc_layer_pair`, an error. `edge_clearance_by.<track|via|pad|pour|hole|silk>`: the edge clearance for that kind, else `edge_clearance`. `smd_to_corner` (0.2 mm): a track's first bend nearer an SMD pad is `smd_to_corner`, unless a via or the net's own pad holds the bend. `smd_neck` (100% unset; `80%` or ppm): a track wider than that share of the pad's face it enters is `smd_neck`. `smd_entry.sides` (`any`, `ends`, `sides`), `.corners` (`forbid`, `allow`) and `.angle` (`axis`, `any`) judge how a track enters a pad (`smd_entry`, `details.broken`). `smd_to_plane_max` (2 mm): a decoupling capacitor's pad on a net with a full pour, further than that from a via into it, or reaching none, is `smd_to_plane`.
- **`same_net.A/B`.** What two items of one net keep apart when they don't touch (`drc_same_net_spacing`): `smd_pad/smd_pad`, `smd_pad/track`, `smd_pad/via`, `th_pad/via`, `track/via`, `via/via`. `smd_pad/via` defaults to the preset's mask expansion plus its solder mask bridge (0.10 mm on JLC), so a via's mask keeps a bridge from the pad's opening.
- **`via_in_pad`.** `forbidden`, `filled` or `allowed`: whether a via may sit in an SMD pad. It defaults to what the preset's fab offers (`jlc-2l` forbidden, `jlc-4l` filled). Via-in-pad is a design choice: a rule scoped to the part says so (`board rules add main vip --scope '{"part":"U1"}' --priority 1 via_in_pad=allowed`).
- **Severities.** `CODE=error|warning|off` per board; `default` takes it back. `net_short`, `net_open`, `net_claim_mismatch` and `board_footprint_unsupported` can't change. A finding judged by a rule names it in `details.rule` (`rule:<id>`, `class:<id>`, `board`, `preset:<name>`) and `details.rule_kind`.
- **Routing and electrical rules** (16.F; each also a scoped rule's field, off until set). Lengths are lengths (`0.5mm`), times whole picoseconds.
  - `layers_allowed=top,bottom`: a track elsewhere is `route_layer` (an error); the router keeps to them.
  - `via_styles=std,0.3,0.6;micro,0.1,0.25,top-in1`: the vias a net may use (ID, drill, diameter, span, mask). Another via is `drc_via_style`; `--via-style ID` on `board route` and `board via add` takes one, and the router takes the first.
  - `vias_max=4`: more vias on a net is `route_via_count`.
  - `corners=45` (`any`, `45`, `90`, `arc`, with `,setback=L` or `,radius=L`): other turns are `route_corner`, and the router's default.
  - `topology=daisy_chain;U1/3,R4/1,J1/4` (`shortest`, `daisy_chain`, `daisy_mid_driven`, `star`, `fly_by`, an optional schedule of pads): a net routed otherwise is `route_topology`, and its ratsnest follows the schedule. Without a schedule the driver pin leads; a net with neither isn't judged, and `board drc`'s `notes` says so ("give topology.schedule").
  - `stub_max=1mm` (a daisy chain's or fly-by's branch, `route_stub`), `exposed_max=20mm` (a net's length on the outer layers, `route_exposed`).
  - `parallel=0.3mm,5mm;0.6mm,15mm,adjacent`: two nets side by side within the gap for longer than the length is `route_parallel` (`adjacent` counts runs on neighbouring layers too).
  - `via_stub_max=0.2mm`: a via's barrel past its last connected layer is `via_stub`; back-drill it (`board via edit --backdrill`).
  - `length.delay_min`, `length.delay_max`, `length.delay_match` (a class's, picoseconds through each layer's phase velocity: `drc_delay`); `pair.neck=gap=G,length=L` and `pair.phase_max` (`drc_pair_phase`).
  - `match_groups.bus={"nets":["d*"],"pairs":["clk"],"tolerance_nm":100000}`: the board's (no `--class`); a member longer or shorter than the group allows is `drc_length`. `"vias_match":true` there, or `length.vias_match=true` on a class, holds its routed nets (each half of a pair) to one number of vias: `route_via_match`.
  - `creepage=3mm`, best as a pair rule (`--scope '{"net":"rail:vin"}' --scope2 '{"net":"rail:gnd"}'`): the two nets nearer than that over the outer surface, round slots, is `drc_creepage` (an error), its path in `details.points`.
  - `layer_clearance=0.3mm`, best as a pair rule too: the two nets' copper on two different layers nearer than that through the board (the stackup's height and the gap across) is `drc_layer_clearance` (an error), one a pair of nets and layers, with how many `places`. Pours don't keep back from it.
  - `routing_priority=3`: stored for the router, judged by nothing.

```sh run=divider
ryueda board rules set main corners=45 via_stub_max=0.2mm parallel=0.3mm,5mm
ryueda board rules add main hv --scope '{"net":"rail:vin"}' --scope2 '{"net":"rail:gnd"}' --priority 20 creepage=2.5mm
ryueda board rules explain main R1/1
```

- **Test points** (16.G; each also a scoped rule's field, off until set). A pad is a test point when its footprint carries the `testpoint` flag (`footprint edit F --flag testpoint`; KiCad's TestPoint library imports with it), when the pad's own property is `testpoint` (KiCad's `pad_prop_testpoint` imports as it, for that pad alone), when its part's category is `test_point`, or when `testpoint_pads` names it.
  - `testpoint_pads={"all":[{"kind":"via"},{"net":"SWD*"}]}`: a query naming more test points, vias or pads. Here `layer` picks what a probe can touch, unlike in other rules: a through pad is on `top` and `bottom`, an inner layer names nothing, and a via (often under solder mask) needs `kind: via` beside it. `{"layer":["bottom"]}` is the bottom's pads, `{"all":[{"kind":"smd_pad"},{"layer":["bottom"]}]}` only its SMD pads, `{"all":[{"kind":"via"},{"layer":["bottom"]}]}` its vias. No check asks whether mask covers a test point.
  - `testpoint=size_min=0.8mm,spacing_min=2.54mm,to_part_min=0.5mm,to_edge_min=1mm,sides=bottom,under_part=forbid,grid=0.05mm`: a style broken is `testpoint_style` (a warning), the broken part in `details.fact` (`size`, `spacing`, `to_part`, `to_edge`, `side`, `under_part`, `grid`).
  - `testpoint_required=one` (`none`, `one`, `each_end`: both ends of the net's longest pad-to-pad path, by routed length): a net short of it is `testpoint_missing`.
  - `testpoint_max=2`: a net holding more is `testpoint_extra`.

```sh run=divider
ryueda board rules set main testpoint=size_min=0.8mm,spacing_min=2mm testpoint_max=2
ryueda board rules add main rails --scope '{"net":"rail:gnd"}' --priority 30 testpoint_required=one
ryueda board rules set main 'testpoint_pads={"kind":"via"}'
```

- **`rules kinds`.** Every rule kind with its unit, scopes, DRC codes and its Altium, Allegro and KiCad names; `--only altium` for one tool's rule types, each covered, or not applicable with its reason.
- **An imported board's rules** are the source's, at its scopes (`altium-…`, `kicad-…` in `rules show`). The import's answer names each rule it left out (`import_rule_dropped`, with a `reason`), and `checks_off` lists the checks the source had turned off, which `board drc` then doesn't run. Read both before trusting a clean DRC.
- **`import_rounding`** in `board drc` and `check` lists the gaps of an imported Altium board that are a few nanometres under their rule here only because the import rounded: each meets its rule in the source file's own units, so it is no error, and it is one again once an item, its footprint or the rule changes. A gap that is short in the source, by however little, stays an error.

## Net classes and impedance

A class groups nets that share rules: power nets wider, USB at 90 Ω.

```sh run=divider
ryueda class add Power --id power
ryueda rail edit vin --class power
ryueda board rules set main --class power track_width=0.5mm
```

`length.*` and `layer.*` rules are a class's: give `--class`. A net or rail with an impedance target (`rail edit --impedance "90 Ohm"`, `net edit --impedance`) has its width and gap solved from the stackup. `board rules explain` says when it is.
