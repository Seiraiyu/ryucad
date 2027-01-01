# Answers and errors: reading what ryueda says

## Every answer is one JSON document

```text
{"ok":true,"result":{…},"warnings":["…"]}
{"ok":false,"error":{"code":"not_found","message":"…","details":{…}},"warnings":[]}
```

- **`result`.** What the command answers. A write's answer says what it wrote; read it rather than reading the files again.
- **`warnings`.** Sentences for you to read: a value rounded, a part placed somewhere other than asked, a check that couldn't run. They are never errors, but they are often why the next step goes wrong.
- **`--pretty`.** Indents the JSON when you read it yourself.
- **`--brief`.** Board writes and `board drc` give counts by code and the first five findings, not every one. Use it in loops.
- **Exit codes.**
  - 0: ok.
  - 1: the command ran and refused, or found errors (`check`, `board drc`).
  - 2: bad arguments (`usage`).
  - 3: no project here (`project_not_found`).
  - 4: a file, the daemon, or a cancel.

  `ryueda errors` lists every code with its exit code.
- **`details`.** Each code declares the keys its details may hold: `ryueda errors <code>` lists them. `hint`, when present, is the next thing to try. `pointer` is the JSON pointer of the value at fault. `param` is the flag or field at fault.

## Errors and what to do

| Code | It means | Do this |
|---|---|---|
| `usage` | the command line doesn't parse | run the command with `--help`; `details.hint` names its guide |
| `not_found` | no object by that name or ID; many kinds have their own code ending `_not_found`: `board_not_found`, `net_not_found`, `pin_not_found`, `board_reference_not_found`, `board_net_not_found`… | list what there is: `ryueda libcomp list`, `ryueda board list`, `ryueda board show main --pads`, `ryueda block show top`; the message usually names the command |
| `board_not_found` | no board by that ID | `ryueda board list` |
| `net_not_found` | no net by that ID or name in that block | `ryueda block show top`; `connect … --new` makes one |
| `invalid_param` | a value the command can't take | `details.param` names it, and `details.known` or `details.wanted` what it takes |
| `invalid_quantity` | a value without its unit, or a unit it can't read | write the unit: `"5 V"`, `100nF`, `0.2mm`, `"4.7 kOhm"` or `4.7kΩ` (not `4k7`, and `1k` only in `parts search`); bare lengths are in the project's unit (mm by default) |
| `invalid_json` | a JSON flag that doesn't parse | quote it in single quotes in the shell, or put it in a file and pass `@file.json` |
| `duplicate_id` | that `--id` is taken | pick another, or edit the existing one |
| `conflict` | the files changed since the revision you gave `--expect` | read again (the answer's `revision`), check that your change still makes sense, and retry with the new revision |
| `conflict`, with `details.tries` | somebody kept saving the file in `details.path` while your command ran; their file is kept and nothing of your command was written | ask again once nobody is saving the project's files |
| `project_not_found` | no ryueda.json here or above | `cd` into the project, use `-C path`, or `ryueda init` |
| `project_exists` | `init` in a folder that has a project | use it; don't init again |
| `check_failed` | a release, an import or a board command refused for the errors a check found | its `details` list them; fix each, then try again |
| `review_not_ready` | a review's newest verdict on the design is `not_ready` | read its `summary`, fix the design, and record a new verdict |
| `route_blocked` | a route would add a DRC error; `details.findings` names it, and `details.fix` what to try | move what blocks it, give `--through X,Y`, change layer with `--via X,Y --to-layer bottom`, or route another way |
| `route_crosses` | the route crosses another net on that layer | change layer with `--via`, or go round with `--through` |
| `route_ambiguous` | walkaround could pass either side | give a `--through X,Y` waypoint on the side you want |
| `nothing_to_undo` | the activity log has nothing left to undo | `ryueda history` shows what was done |
| `no_live_session` | `undo`, `redo`, `history`, `watch` and comments need the project's daemon, and this ran without one | drop `--no-daemon` and `RYUEDA_NO_DAEMON=1`; the daemon starts by itself |
| `undo_conflict` | the files changed after that write, so undo won't overwrite them | look at `ryueda diff`, and make the reverse change yourself |
| `daemon` | the project's daemon didn't answer | `ryueda daemon stop`, then retry (it restarts by itself), or add `--no-daemon` |
| `cancelled` | a long request was cancelled (`ryueda cancel`, Ctrl+C) | run it again if you still need it |
| `io` | a file couldn't be read or written; `details.path` names it | check the path and its permissions |

Any other code: `ryueda errors <code>` gives its title and the keys of its details.

**`check`'s answer.** `check` answers its report whether it passes or not: `ok` is `true`, `result.passed` says whether it passed, and the command exits 1 when it didn't. The report lists findings by section (`faults`, `erc`, `boards`, `supply`, `review`, …). `ryueda check --brief` gives each section's counts grouped by code, with the first three references of each. A board's DRC lists at most 1,000 findings of a code: `truncated` (`{code: count}`) says how many more there are, which `errors` and `warnings` count.

**`check`'s warnings.** `check` also reports warnings that don't fail it: library lint on parts you don't place (`sym_*`, `pad_without_pin`), `parts_cache_stale` when this machine's catalogues are old, and a new board's `board_layer_empty`. Read them once; act on the ones about parts you use.

## Try it

```sh expect-error=board_not_found run=kicad-files
ryueda init
ryueda board show nosuchboard
```

```sh
ryueda errors board_not_found
ryueda errors route_blocked
```
