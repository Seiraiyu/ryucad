# Moving copper to another net: changing a rail or net on a routed board

Moving pins to another net or rail changes the schematic only. The board's tracks, vias and pours keep the net they were drawn on, so `check` reports `net_claim_mismatch` (copper claiming a net its pads aren't on) until you move them too.

## A rail replaced by another

The divider's VIN becomes a 3.3 V rail:

```sh run=divider
ryueda rail add V3V3 --id v3v3 --voltage "3.3 V"
ryueda connect top/r1/1 rail:V3V3 --allow-errors
ryueda connect top/r3/1 rail:V3V3 --allow-errors
ryueda board show main --tracks --vias
ryueda board track edit main s5sqi326sk --net rail:V3V3
ryueda rail delete vin
ryueda check
ryueda board drc main --brief
```

1. **Make the new rail or net.**
2. **Move every pin.** `connect PIN NET` moves a pin that is already on another net. Its pad still touches the old net's copper, a short DRC finds, so the write is refused (`route_blocked`) unless `--allow-errors`: give it, because step 4 settles the short. `net join <block>/<net> INTO` moves all of a block net's pins at once; it can't take a rail as its first argument, so move a rail's pins one by one.
3. **List the copper still on the old net.** `board show main --tracks --vias`, or the items `check`'s `net_claim_mismatch` names. The track IDs are your board's (`s5sqi326sk` is this example's).
4. **Move the copper.** `board track edit main <track> --net NET` moves a track. A via or pour has no `--net` edit yet, so delete it and add it again on the new net (`board via delete`, then `board via add … --net`; `board pour delete`, then `board pour add`).
5. **Delete the old rail or net.** `rail delete` is refused while anything still uses the rail.
6. **Check.** `check` and `board drc` until both are clean.
