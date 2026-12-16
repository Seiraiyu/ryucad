# Libraries: this project's, shared library projects, standards

## This project's library

Every project has a library, `self`: `lib/self/libcomp/<id>`, `lib/self/symbol/<id>`, `lib/self/footprint/<id>`. A bare ID means `self`.

```sh run=divider
ryueda lib list
ryueda lib check
ryueda libcomp list
ryueda symbol list
ryueda footprint list
```

`lib check` judges the library: faults (a pad with no pin, a pin with no pad), symbol lint and footprint lint. `lib check --footprint <id>` and `--symbol <id>` judge one item.

## A shared library project

Several designs can share one library project in the same repository:

```text
mkdir ../passives && cd ../passives && ryueda init --library
ryueda import kicad Passives.kicad_sym Passives.pretty     (in the library project)
cd ../board && ryueda lib add passives ../passives          (in the design project)
ryueda component add top --of lib/passives/libcomp/passives_r_0402 --id r9
```

- **Another repository.** `lib add ALIAS --url URL [--path FOLDER]` names a library there, fetched into a dependency cache and pinned.
- **Updates.** `lib update` moves the pin, with `--dry-run` first; `lib pin` sets it.
- **Where-used.** `ryueda where-used <libcomp>`, run in the library project, lists the designs that place it, in this repository and in `--in` checkouts.

## Symbol standards

A library is judged against its symbol standards: resistor shapes (US or IEC), the grid, pin lengths, name margins, ground and group name patterns, and which side each pin role goes on.

```sh run=divider
ryueda standards
```

```text
ryueda standards set '{"shapes": "iec"}'
ryueda standards --library passives       the standards that judge a library project
```

The symbol lint (`sym_*` findings) reports where a symbol breaks them, and most findings carry the `symbol edit` ops that fix them.
