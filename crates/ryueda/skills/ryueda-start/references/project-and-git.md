# Project and Git: files, commits, diff, merge, releases

## The files

A project is a folder with `ryueda.json`, and JSON files for blocks, designs, rails, classes, boards, layouts and the library. Every file is canonical JSON: write it through ryueda, not by hand, and `ryueda check` tells you if a hand edit broke something.

Commit the project's files. Don't commit renders, exports (`board export --out fab`) or anything under a cache folder, unless the person asks for them.

## Git

ryueda reads and merges its files value by value:

```sh
ryueda git install
ryueda git log
ryueda diff
ryueda diff --netlist --boards
```

- **`git install`.** Registers ryueda's textconv and merge driver in this clone. The installers already did it for your user (`--global`).
- **`git log`.** The project's commits, and what is uncommitted.
- **`diff`.** What changed since HEAD, as values: components, nets and instances by reference path, with `--netlist` the flattened netlists compared, and with `--boards` each board object. `--rev` and the positional revisions compare others (`ryueda diff --help`).

## Merges

After a `git merge` that stops on ryueda files:

```sh
ryueda merge status
```

```text
ryueda merge resolve <conflict ID> --ours | --theirs | --value '<json>' | --repair <repair ID>
```

`merge status` lists every conflict with its sides, its choices and the repairs it offers. Resolve each one, `git add` the files, then commit. `git commit` runs the same check as a hook.

## Releases, BOM and PDM

```sh
ryueda pdm init
ryueda props set d number=100-0001
ryueda release propose d
ryueda release list
ryueda bom
```

- **`pdm init`.** Writes `ryupdm.json`, once per project.
- **`props set`.** Gives a part (a design here, a library component in a library project) its PDM properties.
- **`release propose`.** Writes the record of the next revision, with its content hash and results. It becomes official when the release branch holds it (`release check`, `release sync`).
- **`bom`.** The design's bill of materials, one line per purchasable part. `bom diff` compares two revisions.
- **`release package <board>`.** Builds a board's fab package from its official commit alone.
