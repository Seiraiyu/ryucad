# Agents: this folder is a ryueda project

ryueda {{version}} made it: electronics CAD driven from the command line, a project of JSON files in Git.

- Start with `ryueda docs` (the guides), or the `ryueda-start` skill when it is installed (`ryueda skills install`).
- The loop: one change per command, then `ryueda check`, then render and look (`ryueda render --out sheet.png`, `ryueda board render main --out board.png` for a board `main`), and repeat.
- Every command answers one JSON document. On `"ok": false`, read `error.code` and `error.details.hint`; `ryueda errors <code>` explains a code.
- `ryueda undo` takes back the last write; `ryueda history` lists them.
- Commit the project's files. Renders, exports and caches are outputs: leave them out of Git unless asked.
- Known traps of this version: `ryueda docs ryueda-pitfalls`.
