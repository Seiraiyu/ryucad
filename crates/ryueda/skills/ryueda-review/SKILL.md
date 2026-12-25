---
name: ryueda-review
description: Use when checking or reviewing a ryueda design before it is released or merged - running the checks and design-review checklists, writing a review brief, recording findings and closing them, simulating with SPICE testbenches, running signal and power integrity - or when answering a person's comments, requests and open assumptions on the design.
---

# Checking and reviewing a design

The examples continue the divider from `ryueda-start`: design `d` and board `main`.

## Everything at once

```sh run=divider
ryueda check
ryueda check --brief
ryueda review checklist run --board main
ryueda review brief --board main --out brief
```

- **`check`.** Loads the project from nothing and reports file faults, ERC, the boards, supply, open review findings and open assumptions. Its answer is the report, passing or not: `passed` says which, and the command exits 1 when it is `false`. `--brief` gives each section's errors and warnings grouped by code, with the first three references of each.
- **`review checklist run`.** Runs the design-review checks every design gets (bus pull-ups, floating resets, regulator capacitors, crystal load, USB-C CC, connector ESD, unused inputs, LED current, divider ratios) and the project's own checklists. Its answer gives findings and coverage: per check, what it `judged`, the references that `passed`, how many had `findings`, and what it `skipped` and why. A checklist's `near` check measures on the board `--board` names, and is skipped `no_board` without one.
- **`review brief`.** One answer with everything a reviewer needs: blocks, parts with their data and datasheets, nets with their intent, ERC, testbenches, and with `--board` DRC, SI and PI, plus the checklists and recorded reviews. `coverage` says what each family judged and what passed. `board.pi.setup` lists rails that couldn't be solved for want of data, each with the command that supplies it: setup to do, not a fault on the board. `--out` also writes each sheet and the board as SVG and PNG. Read it, look at the pictures, then record what you find.

## Record findings, then close them

```sh run=divider
ryueda review record add --id rv1
ryueda review record finding rv1 --code review_note --ref top/r1 --message "R1 could be 1%"
ryueda review record list
ryueda review record show rv1
```

An open finding of severity error fails `check` until it is resolved or waived.

- **A check's finding.** Adopt it by its ID rather than retyping it: `review record finding rv1 --from <finding ID>` (add `--board main` for a DRC, SI or PI finding). It takes the check's code, severity and references, and is `cleared` once the check stops reporting it.
- **Fix a finding.** `review record edit rv1 <finding ID>` changes its code, severity, message or references in place.
- **Your verdict.** `review record verdict rv1 ready|ready_with_changes|not_ready --summary "..."` records it against the design's revision. A current `not_ready` fails `check` (`review_not_ready`); after the design changes, the verdict reads `stale`.

Every `--ref` form, adopting, clearing and the verdict: [review records](references/review-records.md).

## Simulate

```sh run=divider
ryueda libcomp sim set myparts_r --builtin r --param r=10k
ryueda sim create RC --design d --ground rail:gnd --id rc --ops '[{"op":"add","source":"vin","kind":"v","at":["rail:vin","rail:gnd"],"wave":{"pulse":["0","5 V","0","1 ns","1 ns","1 s","2 s"]}},{"op":"add","load":"cl","kind":"c","at":["out","rail:gnd"],"value":"1 nF"},{"op":"add","analysis":"tran","kind":"tran","stop":"50 us","max_step":"100 ns"},{"op":"add","probe":"out","net":"out"},{"op":"add","measure":"final","of":"out","what":"value_at","analysis":"tran","at":"50 us","unit":"V","limits":{"min":2.45,"max":2.55}}]'
ryueda sim run rc
```

A testbench runs SPICE on the design itself, with sources and loads around it, and its measures pass or fail against limits. SI and PI run on the board. See [simulation](references/simulation.md).

## Comments from people

A person in the app can pin comments and requests to parts, nets and board objects. At the start of a session:

```sh run=divider
ryueda comments --open --type request
```

Claim a request before working on it, then resolve it naming the write that settled it. A value nobody confirmed is an assumption, which `check` lists until it is resolved. See [comments](references/comments.md).
