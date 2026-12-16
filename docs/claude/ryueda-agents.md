## Skills and docs (decided in ryueda 15.F)

The design is document 1366 in the Coxswain planning project `ryucad-ryukei` ("Skills and docs"), and the plan is 1437. ryucad 49 (design 1436) shares the format and the code.

- **One source.** `crates/ryueda/skills/<name>/SKILL.md` (Agent Skills: `name`, `description`) and `references/*.md`, written for an agent using ryueda, not one building it. There are six skills: ryueda-start, -schematic, -board, -parts, -review and -pitfalls.
  - Each SKILL.md stays under about 100 lines (`ryu_doc::skills::check` refuses over 150) and loads its references only when needed.
  - Each description is the tasks that should trigger it.
  - The examples continue one project (the divider `ryueda-start` builds), so an agent can paste them in order.
  - `_agents.md` is the AGENTS.md template, not a skill (`ryueda docs agents-md`).
- **Embedded.** `build.rs` writes `FILES` (sorted, `/` paths, `include_str!`) and `HASH` (the first 12 hex digits of SHA-256 over path, 0, bytes, 0; `sha2` is a build-dependency only), and `ryueda::skills::shipped()` wraps them. `.gitattributes`' `eol=lf` keeps the hash the same on every platform.
- **Shared code: `ryu_doc::skills`.** It is std only, and ryucad uses the same module:
  - `render`: `{{version}}`, `{{commit}}` and `{{pip_version}}`; a 0.0.0 build drops `=={{pip_version}}`;
  - `stamp`: `metadata` with `<product>-version`, `-commit` and `-skills`;
  - `topics` and `topic`: by name, short name, `skill/ref`, a bare reference when unique, or a template; `not_found` with `candidates` when ambiguous;
  - `check(files, product)`;
  - `install`: the marker `.<product>-skill` holding `<product> <version> <commit>`; a folder without it is never touched; marked folders no longer shipped are removed; each skill is written as `.<name>.new` and swapped in by rename;
  - `installed`;
  - `default_dir`: `$CLAUDE_CONFIG_DIR/skills`, else `~/.claude/skills`;
  - `testing`: `blocks`, `commands`, `words`, `codes` and `issues`.
- **Commands.**
  - `ryueda docs [TOPIC]` prints Markdown, not JSON; an unknown topic is `not_found` with `known`.
  - `ryueda skills list|install [--dir]`; `list` gives each skill's state: installed, stale, missing or foreign.
  - `version.skills` is `{count, hash}`. `same_build` ignores it, and the protocol didn't move.
  - `init` writes AGENTS.md, and a one-line CLAUDE.md (`@AGENTS.md`), when absent, as ryucad's does; `--no-agents-md` skips both, and `server::init` (tests, `import design --init`) writes neither.
- **Help.** This is the owner's ruling, with question 1999. Top-level help ends with where an agent starts. Every other command's help, groups and leaves alike, ends with `Guide: \`ryueda docs <skill>\``: `cli::command()` walks the tree (`guide_for`), appending after a command's own long help. A usage error's `hint` names the guide (`guide_of`). `every_command_names_its_guide` holds it.
- **Can't drift.**
  - `skills_match_the_cli`, in cli.rs's tests where the parser is, parses every `sh` line with `command()`. `sh` blocks hold only runnable `ryueda` lines; syntax goes in `text` blocks.
  - `tests/skills.rs` checks that every errors-table code and every `expect-error=` exists, that `json op=` blocks read as requests, and that every `run=<fixture>` block runs. The fixtures are `kicad-files` (the test library renamed MyParts) and `divider` (ryueda-start's first block run whole), and the blocks of one file share one project per fixture, in order.
- **Shipped.** The installers run `ryueda skills install` by default; `RYUEDA_NO_SKILLS=1` or `RYUEDA_NO_MODIFY_PATH=1` leaves it out, and a failure only warns. Archives carry `share/skills/`, written by the built binary. The smoke test prints and installs them.
- **Pitfalls.** One line each in `ryueda-pitfalls/references/pitfalls.md`, `- **title** (#N): what happens; what to do instead.`, and their issues carry the `agent-pitfall` label. A fix's PR removes its line, and `scripts/skills-pitfalls.sh crates/ryueda/skills` (two `gh` calls) at each release cut catches what it missed.
- **The rule for later plans.** A plan that adds or changes a command updates the skills in the same PR; the drift tests fail otherwise.
