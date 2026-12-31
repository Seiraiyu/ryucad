# For a contributor's agent

You are working on a clone of ryucad for somebody outside the project. This page says where the rules are, what to run on an ordinary computer, and what to leave alone. [CONTRIBUTING.md](CONTRIBUTING.md) is the page for the person.

## Find the rules

1. **`CLAUDE.md`** has the layout of the crates and the principles. Read "What this is", "Layout" and "Kernel principles". Its long command list is for maintainers; most of it isn't for you.
2. **`docs/claude/<area>.md`** records what was decided in each area and why. "Decisions by area" in `CLAUDE.md` says which file is which. Read the one for the code you're changing, before you change it. They are long: search them for the function or word you need.
3. **`docs/claude/kernel-numerics.md`** applies to every change: which arithmetic is allowed, and why results must match to the last bit on every platform.

You will see "design 698", "plan 41.A", "phase 27", "Coxswain" and `cox` commands. They refer to planning records that aren't public. Skip them. What you need from them is in `docs/claude/`; if it isn't, ask in the issue.

## What to run

Work on one crate at a time. Building or testing the whole workspace takes long and isn't needed.

```sh
cargo test -p <crate> <part of a test's name>    # while you work
cargo test -p <crate>                            # before you finish, for a small crate
cargo clippy -p <crate> --all-targets -- -D warnings
cargo fmt --all -- --check
```

- **The first build can take 20 minutes with little output; run it in the background; a timeout is not a failure.** Clippy is a second long wait, about 9 minutes on an older four-core machine, because it checks every dependency afresh.
- **Allow about 7 GB of disk** for one crate's `target/`. On a machine with 8 GB of memory, add `-j2` to each `cargo` command that builds.
- **`ryukei`, `ryucad` and `ryueda` are large.** Run the tests near your change, not the whole crate, and say which you ran.
- **Some tests are ignored in a debug build** because they take minutes there. Run one with `cargo test -p <crate> --release --test <file> <name>`.
- **A passing test may not have run.** Tests that need downloaded files or a graphics adapter return early and pass without them. If yours needs one, say so.
- **You don't need** the devcontainer, OCCT, KiCad, a GPU, nightly Rust or the benchmarks for an `agent-ready` issue. CI runs the platforms you don't have.

Write the test first and see it fail, then make the change, and say that you did. Where an issue asks for the same change in several places, check each one unless it says one is enough.

## What not to touch

- **Files under `tests/golden/`, and any `manifest`.** If a test says one no longer matches, find out why first. Only update it (`UPDATE_GOLDEN=1`, `UPDATE_MANIFEST=1`) when the issue expects it, and list what moved.
- **`.github/`, the `install*` scripts, `packaging/`, and versions.** The version in `Cargo.toml` stays `0.0.0`.
- **`Cargo.toml` dependencies.** Don't add or update one.
- **A test that is in your way.** Don't loosen, skip or delete it. Say what it does.
- **Code outside the issue.** Mention what you noticed; don't fix it here.

Never copy from, or read, GPL source (KiCad, FreeCAD) for this work.

In code that computes geometry, don't call `f64::sin`, `mul_add` and the like: use `ryukei::math`. Clippy refuses them.

## Before you finish

Report to the person, for the pull request:

- what you changed and why, in a few sentences;
- each command you ran, with the end of its real output;
- what you did not run or could not check;
- anything in the issue you did differently.

Commit on a new branch. Don't push, open a pull request or comment anywhere until the person says so. If you've tried twice and it still fails, stop and write down what you tried and what happened.
