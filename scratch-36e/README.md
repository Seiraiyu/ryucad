Scratch, never merged: ryukei 36.E's per-body length check (#2035).

1. `RACE_PROFILE_OUT=race-main.txt` at main 55b8b1f38 (no probe).
2. On this branch: `PROBE_BOUND=1 RACE_PROFILE_OUT=race-36e-2.txt cargo test -p ryukei-bench --features view-times --release --test race_profile -- --ignored --nocapture 2> probe.log`,
   then `awk '/^BODY/{b=$2} /^BOUND/{print b, $2, $3, $4, $5, $7}' probe.log > bounds.txt`.
3. `python3 rule.py` prints every changed body with its bound and the faults (none).
