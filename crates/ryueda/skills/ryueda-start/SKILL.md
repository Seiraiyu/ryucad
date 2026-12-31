---
name: ryueda-start
description: Use when you are asked to design electronics (a schematic, a PCB, a footprint) with the ryueda CLI, or you find a ryueda project (ryueda.json) and need the working loop, how to name things, undo and dry runs, or what an error means. Start here before the other ryueda skills.
---

# Working with ryueda

ryueda is electronics CAD you drive from the command line. A project is a folder of JSON files in Git. Every command prints one JSON document:

```text
{"ok":true,"result":{…},"warnings":[…]}                                   exit 0
{"ok":false,"error":{"code":"…","message":"…","details":{…}},"warnings":[…]}   exit 1 to 4
```

On an error, read `error.code`, then `error.details.hint` when there is one. `ryueda errors <code>` explains any code. The common ones and their fixes are in [answers and errors](references/answers-and-errors.md). Read `warnings` too: they say what a write did that you may not expect.

Unsure of a flag's JSON? `ryueda schema <command>` gives its schema and an example; a fault's `pointer` names the field. A JSON flag also takes `@FILE` (relative to `-C`) or `-` (stdin), and `<command> --help --json` lists a command's flags.

## The loop

Repeat after every few writes:

1. **Write.** One change per command: `component add`, `connect`, `board place`, `board route`.
2. **Check.** `ryueda check` covers files and ERC; its answer's `passed` is `false` on any error, and it exits 1. On a board, also run `ryueda board drc main --brief`.
3. **Look.** Render, then open the PNG and look at it: `ryueda render --out sheet.png` for a schematic, `ryueda board render main --out board.png` for a board. A check can pass on a picture a person would reject.
4. **A person can watch.** `ryueda open` shows the project live in the desktop app; `app_failed` says why no window came.

Many writes at once: `ryueda batch ops.jsonl` runs them as one write, judged at its end, one undo. A script: `ryueda session --stdio` takes one JSON-RPC request a line. See [daemon and live](references/daemon-and-live.md).

## A first project, end to end

This assumes a KiCad library in `kicad/` (a `.kicad_sym` symbol file and a `.pretty` footprint folder). Without a library, see the `ryueda-parts` skill.

```sh run=kicad-files
ryueda init
ryueda import kicad kicad/MyParts.kicad_sym kicad/MyParts.pretty kicad/MyParts.3dshapes
ryueda libcomp list
ryueda rail add VIN --id vin --voltage "5 V"
ryueda rail add GND --id gnd
ryueda block create Divider --id top
ryueda component add top --of myparts_r --id r1 --value 10k
ryueda component add top --of myparts_r --id r2 --value 10k
ryueda component add top --of myparts_r --id r3 --value 100k
ryueda net add top OUT --id out
ryueda connect top/r1/1 rail:VIN
ryueda connect top/r1/2 OUT
ryueda connect top/r2/1 OUT
ryueda connect top/r2/2 rail:GND
ryueda connect top/r3/1 rail:VIN
ryueda connect top/r3/2 rail:GND
ryueda design create Divider --root top --id d
ryueda check
ryueda render --out divider.png
ryueda board create Main --design d --rect 9,9 --id main
ryueda board place main R1 --at 3,3
ryueda board place main R2 --at 6,3
ryueda board place main R3 --at 4.5,6
ryueda board route main --from R1/2 --to R2/1 --layer top
ryueda board route main --from R1/1 --to R3/1 --layer top
ryueda board route main --from R2/2 --to R3/2 --layer top
ryueda board status main
ryueda board drc main --brief
ryueda board render main --out board.png
```

**Give IDs.** Write `--id r1`: readable IDs are what you type next, and they stay the same when you edit. Without `--id`, IDs are random. `libcomp list` gives the IDs the import made.

## Naming things

Every command takes every form ryueda prints for a thing, and answers the one it read in `resolved` (`{"R1": "top/r1"}`). A name two things share is refused `ambiguous_ref`, listing them; a name of nothing is `not_found`, with the closest names and the forms. Each argument's `--help` lists its forms. To see what a form reads as without running anything, `ryueda resolve --any <text>…` answers each with its `canonical` form and `kind` (plain `resolve` takes review thread anchors only).

| What | Forms | Example |
|---|---|---|
| A component | `<block>/<component>`, its designator, `<design>:<path>`, `<board>:<designator>` | `top/r1`, `R1`, `d:r1`, `main:R1` |
| A pin or pad | any component form, then `/<pin>` (or the pad's number) | `top/r1/2`, `R1/2`, `main:R1/2` |
| A net in a block | its ID or name, in any case, or `<block>/<net>` | `OUT`, `out`, `top/out` |
| A rail (a project-wide net) | `rail:<name or ID>`, `<block>/rail:<name>`, or its name alone | `rail:VIN`, `VIN` |
| A library item | `lib/<alias>/<kind>/<id>` | `lib/passives/libcomp/r_0402` |
| A board object, as findings name it | `<board>:<kind>/<id>` | `main:track/t1` |

**The board may be left out.** In a project with one board, every `board` command takes it as given: `ryueda board status`, `ryueda board place R1 --at 10,10`. With two or more, name it; the refusal lists them.

## Safety

- **`--dry-run`.** Every write takes it, `undo` and `redo` too: it answers what the write would do and writes nothing. Its `checks.boards` is each board's DRC delta (`drc.added`; `drc.added_errors` counts its errors), and `checks.erc` each design's ERC delta. On a read it is refused (`invalid_param`).
- **Writes that add DRC errors are refused.** Any write that adds a DRC error to a board (a placement overlapping another part, a footprint edit shorting two nets, a pin moved onto copper of another net) is refused with `route_blocked`, its `findings` and the `board`, and nothing is written. Unrouted nets and unplaced parts don't count. `--allow-errors` writes it anyway and lists what it let through in `allowed`; use it only for an error a later write settles. Rules, waivers, presets, imports and envelopes are never refused: `board drc` reports what they find.
- **`ryueda undo`, `ryueda redo` and `ryueda history`.** Every write is one undo step. They work through the project's daemon (it starts by itself). Under `--no-daemon` or `RYUEDA_NO_DAEMON=1` they are refused with `no_live_session`, so keep the daemon if you want undo.
- **`--expect <revision>`.** A write is refused with `conflict` if the files changed since you read them. Use it when a person or another agent works on the same project.
- **Git.** Commit when `ryueda check` passes. See [project and Git](references/project-and-git.md).

## More

| Read | When |
|---|---|
| [answers and errors](references/answers-and-errors.md) | an answer or a refusal you don't understand |
| [project and Git](references/project-and-git.md) | files, commits, diff, merge, releases, BOM |
| [daemon and live](references/daemon-and-live.md) | the daemon, `--as`, a person watching, comments for you |
| skill `ryueda-schematic` | blocks, components, nets, laying out sheets |
| skill `ryueda-board` | stackups, placement, routing, pours, DRC, fabrication files |
| skill `ryueda-parts` | finding parts, libraries, footprints, symbols |
| skill `ryueda-review` | checking a design before release, testbenches, review records |
| skill `ryueda-pitfalls` | the traps of this version (read it once) |

No skills installed? `ryueda docs <name>` prints any of these, for example `ryueda docs board`.
