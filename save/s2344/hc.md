Hosted results at e86a38d8d, all green:

| Run | What | Result |
|---|---|---|
| [52873004573](https://github.com/Seiraiyu/ryucad/actions/runs/52873004573) | CI | 26 of 26 jobs |
| [52873058859](https://github.com/Seiraiyu/ryucad/actions/runs/52873058859) | ryukei's and ryucad's release suites, the OCCT race, three pinned Voron printers, timing | 22 of 22 jobs |
| [52873370942](https://github.com/Seiraiyu/ryucad/actions/runs/52873370942) | Fuzzing, 15 minutes each | `boolean` 459 runs, `tolerant` 931, no finding |

**Timing against main** (hole, countersink and pocket patterns, three machines, 7 alternating runs each, median): -4.4% to +2.4%.

The last two ran from a scratch branch that merges this head and changes only workflows and test scripts. 459 and 931 fuzz runs are few. The longer runs, on c1364bc3b's kernel, were also clean.

Still to come: every comparison set in full on this head (52874811428), and the table made again with a second judge, because `point_in_body` turned out to be wrong in small pockets (#2416).

🤖 Generated with [Claude Code](https://claude.com/claude-code)
