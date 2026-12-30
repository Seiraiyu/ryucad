# Contributing

You don't need to know CAD, Rust or this code base to help. Most of ryucad is written by AI agents that people direct, and contributions can be made the same way: you paste a prompt, your agent does the work, and you check it before anything is sent.

There are three ways in, easiest first.

## 1. Report a problem

Start your agent in the folder where the problem happened and paste this:

```text
Help me report a problem with ryucad (https://github.com/Seiraiyu/ryucad).
Write the report to a file called ryucad-report.md. Do not post anything.

1. Ask me what I was trying to do and what went wrong, if I haven't said.
2. Get the version: run `ryucad version` (or `ryueda version`,
   `ryuplm version`, whichever the problem is in). Name my operating system.
   If it isn't the latest release, say so in the report.
3. Make the smallest example that shows it. Work in a new empty folder, never
   in my project. Best is a short list of commands that starts with
   `ryucad init --unit mm` (or `ryueda init`) and ends with the problem.
   Remove steps until removing one more makes the problem go away. If a step
   needs a file, write its text into the steps.
4. Run the example once more from an empty folder and copy the real output.
   If you can't make it happen again, say so; never guess at output.
5. If it needs a file of mine, do not copy the file. Tell me which file and
   why, and let me decide: reports are public.
6. Search https://github.com/Seiraiyu/ryucad/issues, open and closed, for the
   same problem, with two or three different words: the command, the error's
   code, what I'd call it. If it is there, stop and give me the link and
   anything new we found. If you can't search, say so in the report.
7. Write ryucad-report.md with these headings:
   What happened / Steps / Expected / Version and system / What I didn't check.
   Leave out names, e-mail addresses, home folder paths and anything about
   my company or its products.

Stop what you started (`ryucad daemon stop`, or ryueda's). Then show me the
file and stop.
```

Read the file, then paste it into a [new bug report](https://github.com/Seiraiyu/ryucad/issues/new?template=bug.yml).

**Everything in an issue is public, for good.** Don't attach a customer's model, a board under NDA, or anything you couldn't put on your own website. If the problem only shows in a file you can't share, say that, and describe the file: its format, the program that wrote it, and roughly how big it is.

## 2. Take an issue that is ready for an agent

Issues labelled [`agent-ready`](https://github.com/Seiraiyu/ryucad/issues?q=is%3Aissue+is%3Aopen+label%3Aagent-ready) can be tested on a laptop and need no private files, and most are small. Each one has a prompt, in a comment, that says what to change, which files to read, how to prove it works, and when to stop.

These issues aren't held open for outside contributors. Anyone may take one, our own agents included, and it's first come, first served. New ones are added regularly, as we sort through the open issues.

1. Check that nobody has commented that they're taking it, and that no open pull request fixes it. Then comment that you're taking it, before you start.
2. Fork and clone the repo, start your agent in it, and paste the issue's prompt.
3. Read what it did. You don't have to follow every line, but the tests it says it ran should have their output in the pull request.
4. Open the pull request from your fork. The template asks what was run, what wasn't, and which agent you used.

If your agent gets stuck, say where in the issue. A clear account of what didn't work is useful, and somebody can pick it up from there.

You need [Rust](https://rustup.rs) and Git. The repo picks its own Rust version. The first build can take 20 minutes with little output; run it in the background; a timeout is not a failure. Clippy, the lint check, is a second long wait the first time, because it checks every dependency afresh. After that, a change takes much less. Allow about 7 GB of disk for one crate. [AGENTS.md](AGENTS.md) tells your agent what to run and what to leave alone.

## 3. Something bigger

For a new feature, a new file format or a change to how something works, [open a discussion](https://github.com/Seiraiyu/ryucad/discussions/new?category=ideas) before writing code. Say what you're trying to do and what stops you today. Much of the roadmap is already planned, so we can tell you whether it's coming, or where it would fit.

## What you get back

- **An answer.** We aim to answer within a few days.
- **A review that says exactly what to change**, in words you can paste to your agent. If we close a pull request, we say why and what would be accepted instead.
- **Credit in the release notes** of the version your change ships in.

CI doesn't start by itself on a pull request from outside: a maintainer starts it after a first look. Until then, the tests you ran are the evidence.

## What we turn down

- **New dependencies**, unless a discussion agreed to them first.
- **GPL code, or work derived from it.** That includes code an agent wrote after reading KiCad's or FreeCAD's source. Reading a program's output or its published file format is fine.
- **Changed reference results with no reason given.** Files under `tests/golden` hold exact results that every platform must reproduce. If yours move them, say which ones and why.
- **Modelling features in the viewer.** People watch, point, measure and comment there; agents model through commands.

Contributions are under the repo's licence, [Apache-2.0](LICENSE).
