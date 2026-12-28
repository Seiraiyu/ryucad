# The traps, one line each

- **A `board place` whose designator lands on a pad is refused** (`route_blocked`, `silk_over_pad`, 16.B): run the refusal's `details.fixes[0].command`, which places it clear in the part's frame, or move the part.
- **`--backdrill L` keeps layer `L`** (16.F): it drills from the far surface up to `L`, so on four layers a via joined on `top` and `in1` takes `--backdrill in1` (drilling out `bottom` and `in2`); naming a layer its net meets it on is refused `invalid_param` with that `details.layer`.
- **`length.delay_*` are a class's, `match_groups.*` the board's** (16.F): give `--class` for delays and leave it out for match groups; a stackup layer without `er_ppm` makes a net's delay uncertain, and `drc_delay` says so rather than judging it.
- **A creepage rule on the defaults judges every pair of nets** (16.F): give it as a pair rule (`--scope` and `--scope2`) on the nets that carry the voltage, or every nearby pair of signals is `drc_creepage`.
- **SI limits need a drive** (16.G): `overshoot_max_ppm`, `undershoot_max_ppm`, `top_min_ppm`, `base_max_ppm`, `flight_max` and `slope_min_v_per_ns` without the channel's `--drive` are refused (`invalid_document` at the limit's pointer), and `--drive none` is refused while they remain; take the limits off first.
- **A drive faster than the band is flagged, not resolved** (16.G): a `rise` under the band's own (`band.rise_ps` in the run's answer) is judged at the band's rise with an `si_out_of_range` warning (`segment: "drive"`); raise `--band`'s top to see the drive's edge.
- **A drive's impedance replaces `from`'s termination** (16.G): give one or the other; a channel with both is refused at `/from/termination`.
- **Board lint doesn't fail `check`** (16.H): its findings are warnings, so `check` passes a board that scores 20; read `boards[].lint.score`, or make a rule count with `board lint configure main --severity CODE=error`.
- **`pcb_off_grid` skips parts an import placed** (16.H): an imported board can be wholly off the grid with nothing said; `board lint configure main --param pcb_off_grid.imported=1` judges them too.
- **`find-site` offers places a write then refuses** (#1998): a `--via` site can cut another net's reference plane (`drc_reference_void`), and a `--part` site can overlap a courtyard (`drc_courtyard_overlap`); try the site with `--dry-run` before you count on it.
- **A route refused by one obstacle gives no figure** (#1999): "nothing legal goes round" a lone hole or pad doesn't say what clearance was used; read the rule with `ryueda board rules explain`, and move the path away a little at a time.
- **A dry run mixes errors with warnings** (#2000): a route's `drc.added` lists both, and only errors stop `board export`; look at each finding's `severity`.
- **`board pair` can bend at its pads** (#2001): its fan-out legs may add `smd_to_corner` or `smd_entry`; reroute each half's end with `board route`, straight off the pad for 0.2 mm first.
