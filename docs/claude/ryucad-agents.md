## Agent skills and docs (decided in ryucad phase 49)

The design is document 1436 in the Coxswain planning project `ryucad-ryukei` (#1640, #1643). Plan 49.A built the binary's half, and 49.B the installers'. The shared module, `ryu_doc::skills`, is ryueda 15.F's (`shared-crates.md`).

- **What.** `crates/ryucad/skills/` holds six skills in the Agent Skills format: `<name>/SKILL.md`, whose frontmatter holds only `name` and `description`, plus `references/*.md`. The skills are `ryucad-start`, `ryucad-parts`, `ryucad-python`, `ryucad-assemblies`, `ryucad-deliver` and `ryucad-fields` (ryufield 1.C). Beside them is `_agents.md`, the template `init` writes. They are written for an agent using ryucad, not one building it:
  - a SKILL.md under 150 lines that says where to look next;
  - descriptions phrased as tasks;
  - examples that run as pasted;
  - errors with their fixes;
  - pitfalls, each naming its issue.

  Shell blocks with lines other than `ryucad` (pip, python) are `bash`, not `sh`.
- **Embedded.** `build.rs` writes `FILES` (paths and texts, sorted, by `include_str!`) and `HASH` (12 hex of SHA-256 over path, 0, bytes, 0), by ryueda's rule. sha2 is a build-dependency only. `ryucad::skills` serves them through `ryu_doc::skills`, which:
  - renders `{{version}}`, `{{commit}}` and `{{pip_version}}` (`=={{pip_version}}` vanishes for 0.0.0);
  - stamps `metadata`;
  - finds topics;
  - installs.
- **Commands.**
  - `ryucad docs [TOPIC]` prints Markdown, not the envelope. An unknown topic is `not_found` with `topic` and `known`, and an ambiguous one has `candidates`. `agents-md` is the template.
  - `skills list` gives each skill's state: installed, stale, missing or foreign.
  - `skills install [--dir]` installs to `$CLAUDE_CONFIG_DIR/skills`, else `~/.claude/skills`. It replaces only folders with `.ryucad-skill`, writing `.<name>.new` and renaming it in, and removes marked folders no longer shipped. A relative `--dir` is `-C`'s. Its arg id is `into`, because `dir` is the global `-C`'s and would take its value.
  - `version` reports `skills: {count, hash}`.
  - `--print-request` prints any model command's batch op `{"method", "params"}` without sending it (`built_request` is the one place a request is built).
  - `init` writes AGENTS.md and `CLAUDE.md` (`@AGENTS.md`) when absent; `--no-agents-md` leaves both out.
- **Help.** `with_guides` ends every command's help with `Guide: ryucad docs <topic>`. The topic comes from `HELP_TOPICS`, by top-level command, else `start`. The top level's help ends with the agent paragraph. `every_command_names_its_guide` holds it.
- **Doctor.** Skills of another version in the default folder are an envelope warning, `skills_stale: …`, not a doctor issue: `healthy` judges the project, not the user's folder. The CLI tests give each run its own `CLAUDE_CONFIG_DIR`.
- **Installers (49.B).** `install.sh` and `install.ps1` run `ryucad skills install` once the binary is in place and old daemons are stopped. In `install.ps1` that comes after the antivirus check's first run, so a blocked install never wrote skills. They say where the skills went and which.
  - `RYUCAD_NO_SKILLS=1` leaves them out, and so does `RYUCAD_NO_MODIFY_PATH=1`, since `~/.claude` is the user's.
  - No outcome fails the install. A skipped foreign folder is a warning. A pinned older binary (exit 2, `unrecognized subcommand 'skills'`) is named as shipping none.
  - The folder is the binary's choice (`CLAUDE_CONFIG_DIR`), never the script's.
  - `test-install.sh` and `.ps1` hold seven cases each. The `.ps1` one compiles its older stand-in with .NET Framework's `csc.exe`.
  - Release archives carry `share/skills/`, written by the built binary in `release.yml`'s stage step and checked by its smoke step. `crates/ryueda/tests/release.rs` (`ryucads_release_carries_the_skills`) checks the wiring, and `smoke.sh` runs `docs`, `docs holes` and `skills install --dir`.
- **Drift.**
  - `cli.rs`'s `skills_parse_against_the_cli` parses every line of every `sh` block.
  - `tests/skills.rs` checks the format (`skills::check`), that every `` `ryucad docs X` `` resolves, that the codes in `errors.md` tables and in `expect-error=` are in `Code::ALL`, one `(#NNNN)` per pitfall, and a `run=` block in every parts reference and the Python skill.
  - Its `skills_run` runs every ```` ```sh run=<fixture> ```` block through the daemon, in a fresh folder per file and fixture. `expect-error=<code>` applies to the block's last command.
  - The ```` ```python run= ```` blocks run against `python/src`; `RYUCAD_REQUIRE_PYTHON` makes a missing python3 fail.
  - The ```` ```json op=<method> ```` blocks go through `Request::from_rpc`.
  - The recipes name real stable names. When the kernel's naming moves, `skills_run` says where.
- **Pitfalls.** `ryucad-start/references/pitfalls.md` has one line each: `- **what** (#NNNN): what happens; what to do.` Each issue carries the `agent-pitfall` label, and whoever files an issue an agent will trip over adds it. `sh scripts/skills-pitfalls.sh crates/ryucad/skills` (shared with ryueda) names entries whose issue is closed or unlabelled, and open labelled issues with no entry; the release cut runs it before the tag. The PR that fixes the issue removes its line.
- **The agent round (49.B).** A fresh agent with only a release-shaped install built the bake-off's housing and a part of its own: through a local mirror (`RYUCAD_DOWNLOAD_BASE`), the client's wheel (`PIP_FIND_LINKS`) and a shim logging every call. It took 33 calls, no refusals, the client and one full `part.ensure` per batch. Its report is in the planning project. Run one again when the skills change shape.
