# Daemon and live work: speed, participants, a person watching

## The daemon

The first command in a project starts its daemon, which keeps the project loaded so later commands answer in milliseconds. You never start it yourself.

```sh
ryueda daemon status
ryueda daemon stop
```

- **`--no-daemon`** (or `RYUEDA_NO_DAEMON=1`): run one command in this process instead. It is slower, and it is the way round a daemon that misbehaves.
- **A refusal with code `daemon`:** `ryueda daemon stop`, then retry.

## Many writes: a batch

`ryueda batch FILE` (or `-` for stdin) runs many writes as one: an object `{"ops": [...]}`, a bare array, or one `{"method": …, "params": …}` a line. The ops run in order, each seeing the ones before it, and DRC is judged once on the end state, so a change whose middle steps fail DRC (pins moved, then their copper) goes through. The first refusal stops it with nothing written, naming the op. One history entry, one `undo`. `--dry-run`, `--allow-errors` and `--expect` apply to the whole batch, never to one op. Undo, redo, imports and library changes can't be batched.

```text
ryueda --print-request net add top OUT2 --id out2     the {method, params} a command sends, for a batch's ops
```

## A script: one session

`ryueda session --stdio` reads one JSON-RPC 2.0 request a line on stdin (`{"jsonrpc":"2.0","id":1,"method":"net.add","params":{…}}`) and answers each on stdout, in order, through one daemon connection as one participant. Relative paths mean the script's folder. EOF ends it; Ctrl+C cancels a long request.

## Who you are

Writes are logged under a participant name: `agent` by default. Give your own with `--as NAME` or `RYUEDA_PARTICIPANT=NAME` when several agents work on one project, so `ryueda history` and the people watching can tell you apart.

```sh
ryueda participants
ryueda history --limit 5
```

## A person watching

`ryueda open` opens the project in the desktop app. The person sees every write as you make it and can select, highlight and comment. They don't model in it. It answers after about 2 seconds, once the window has stayed open; `app_failed` gives the app's own reason (no display, no graphics adapter), and renders still work without it. `ryueda open --document main/fab` opens it on one of a board's documents. To point them at something:

```sh
ryueda highlight top/r1
ryueda view --help
```

## Comments and requests for you

A person can pin comments to parts, nets and board objects, and a **request** asks you to do something. At the start of a session, and whenever `watch` tells you:

```sh
ryueda comments --open --type request
```

```text
ryueda comment claim <id>                          before you work on it
ryueda comment resolve <id> --change <entry>       the write that settled it (`ryueda history`)
ryueda comment reply <id> --text "…"               a question back
ryueda comment reject <id> --note "why"            you won't do it
ryueda watch --topic comments                       wait for new ones
```

A value nobody confirmed (a guessed part number, an assumed current) is an **assumption**: mark it on the write with `--assume "text" --confirm "what would confirm it"`, so `ryueda check` lists it until someone confirms it. See the `ryueda-review` skill.
