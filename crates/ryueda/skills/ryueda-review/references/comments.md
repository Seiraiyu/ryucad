# Comments, requests and assumptions

Comments live in `comments/<id>.json`, committed with the project. They go through the daemon, so a person's window hears each one as it happens.

## Requests for you

```sh run=divider
ryueda comment add top/r1 --text "make R1 12k" --request --id c1
ryueda comments --open --type request
ryueda comment claim c1
ryueda component edit top/r1 --value 12k
ryueda history --limit 1
ryueda comment resolve c1 --note "R1 is 12k"
```

1. **List them at the start of a session.** `comments --open --type request`; `ryueda watch --topic comments` waits for new ones.
2. **Claim one before you work on it** (`comment claim`), so others see you have it.
3. **Do the work.**
4. **Resolve it.** `comment resolve <id>` with `--note` saying what you did, and `--change <entry>` naming the write that did it (`ryueda history` gives the entry), or `--commit`.
5. **Can't or won't?** `comment reply <id> --text "…"` asks back; `comment reject <id> --note "why"` declines it.

A comment pins to references as `comment add` takes them: `top/r1`, `top/out`, `top/r1/2`, `main:R1`, `main:R1/2`, `main:track/<id>`, or an area (`--area main:X0,Y0,X1,Y1`). A request may carry a suggested write (`--suggest`), checked as a dry run.

## Assumptions

A value nobody has confirmed (a part number you guessed, a current you assumed, a tolerance taken for granted) is an **assumption**. Mark it so it isn't lost:

```sh run=divider
ryueda assume top/r1 --text "R1 is 1%" --confirm "the BOM's tolerance column" --field value --id a1
ryueda check
```

Or mark it on the write that makes it: `ryueda component edit top/r1 --value 4.7k --assume "4.7k gives 1.6 V" --confirm "the ADC's datasheet range"`.

`check` lists each open assumption (`assumption_open`) until it is resolved: `comment resolve a1 --verdict confirmed --evidence "…"`, or `--verdict corrected` after you fix the value. Never leave an assumption only in chat.
