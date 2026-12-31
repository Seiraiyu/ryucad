Every boolean on main does more work than on 0.13, and one commit added it: 4cfaaf618, "ryukei 31.C: neutral keys around blends and booleans (#1711), own-tolerance edges (#1759)" (#1956).

**Instructions** (millions, one thread, valgrind's callgrind, one boolean of a plate and N round tools):

| commit | 100 holes | 400 holes | 100 countersinks |
|---|---|---|---|
| 50573278d, its parent in ryukei | 311.7 | 1,786.6 | 312.2 |
| **4cfaaf618** | **338.5** | **1,906.5** | **339.5** |
| cbb25adfe, main on 2026-12-30 | 338.1 | 1,907.1 | 344.2 |

Counted at 6e00be264, where 0.13 split off, and at each of the 34 commits after it that touch ryukei's source, `ryu-math` or the workspace's manifests. No other commit moves the holes by more than about 0.3%.

**Time**, main (cbb25adfe) against release/0.13 (d85789c14), by medians on three hosted machines (Xeon 8370C, EPYC 9V74, EPYC 7763):

| case | one thread | several threads |
|---|---|---|
| 100 holes | +13 to +17% | +21 to +23% |
| 400 holes | +9 to +11% | +12 to +15% |
| 1,000 holes | +7 to +9% | +8 to +9% |
| 1,000 countersinks | +8 to +10% | +9 to +11% |
| 1,000 pockets | +12 to +15% | +16 to +17% |

I timed the two ends only, not the commit alone, so some of the time may come from elsewhere.

**Why.** Since that commit, `boolean` first copies the target and every tool under names that depend on their arrays alone, runs under a neutral key, and renames the result, its journal and its recipes back. In the function tables for 400 holes, most of the growth that shows is in allocation, freeing and `memcpy`; the arithmetic is about the same.

**What it bought.** #1711: a boolean's result doesn't depend on the caller's key. That should stay.

**Wanted.** The same results with less copying. Ideas, none tried: rename in place in the body the boolean copies anyway, share the arrays that hold no names, or map names only where their order is used. No golden hash should move.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
