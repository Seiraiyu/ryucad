# Queries: finding copper, parts and sheet items by what they are

`ryueda query` answers "which items are these?" on a board (`--board ID`) or in a block's sheets (`--block ID`), never both. It prints the matching references (`main:track/t1`, `top/r1`, …), at most 10,000 of them, and `count`, the number of every match. Use those references in other commands, or ask a person's window to select them with `select --query`.

```sh run=divider
ryueda query "kind=track net=out" --board main
ryueda query "kind=part value=10k" --board main
ryueda query "kind=pad | kind=track" --board main
ryueda query "within=0.5mm:(kind=pad net=out) kind=track" --board main
ryueda query "kind=part" --block top
ryueda query "kind=via !net=rail:gnd" --json
```

## The text form

- `key=value` matches exactly, and `key~pattern` matches a glob (`net~USB_*`). Quote a value that holds spaces.
- Terms separated by spaces must all match. `a,b` matches either value of one key (`layer=top,bottom`). `a | b` matches either term, even across keys.
- `!term` matches what the term doesn't, parentheses group terms, and `*` matches everything.
- A parameter is compared the way `parts search` compares it: `capacitance>=100nF`.
- `--json` parses the text without reading a board and prints both forms, the text and the typed JSON. A rule's scope takes the JSON, so paste it there.

## Kinds

- **On a board:** `track`, `arc` (a track with an arc), `via`, `pad`, `smd_pad`, `th_pad` (a pad on inner layers or on both sides), `pour`, `plane`, `graphic`, `text`, `silk`, `hole`, `courtyard`, `body`, `part`, `outline`, `keepout` and `drawing`. `pad` takes both kinds of pad.
- **On sheets:** `part`, `pin`, `wire`, `net`, `label`, `port`, `rail`, `bus`, `note`, `region` and `sheet`.

## Selection terms

- `net`, `layer`, `class` and `pair` match by the board's rules.
- `finding` matches a code with an unwaived finding on the item, from the board's kept check or the sheets' ERC.
- `tag` matches a part's tags, `dnp` included.
- `value` and `category` match a part's value and category. A parameter name compares the part's parameters, the component's own winning over its library component's.
- `within=<length>:(query)` matches copper within that distance of copper the inner query matches, up to 50 mm. Only items with copper reach or are reached.

A query that names one of these selection kinds or terms is refused as a rule's scope (`query_invalid`). Rules take only the copper kinds and keys.

## Selecting in a person's window

```sh
ryueda select --query "kind=via net=rail:gnd" --board main
ryueda select --query "kind=part tag=dnp" --block top --add
```

`select --query` selects every match, with no cap, and goes through the daemon to the participant who is attached. `--add` and `--remove` change the existing selection rather than replacing it.

## Errors

| Code | It means | Do this |
|---|---|---|
| `query_invalid` | the text doesn't parse, or names an unknown key or kind; `details.at` gives the position, and `details.keys` and `details.kinds` what is allowed | fix the term at `details.at` |
