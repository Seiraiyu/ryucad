
## How to work

- Everything for this job is in `{{DIR}}`. Model in `{{DIR}}/project`, which is empty: start with `ryucad init --unit mm`.
- Your shell forgets its settings between commands, so begin every command with `. {{DIR}}/env.sh && cd {{DIR}}/project &&`.
- Read `{{DIR}}/skills/ryucad-start/SKILL.md` first. The other folders in `{{DIR}}/skills` cover parts, assemblies and delivery.
- Use the `ryucad` command line only, not its Python client.
- Read and write nothing outside `{{DIR}}`. In particular, don't read the repository your session started in, its documents, its planning project or your saved memories. Don't use the web, and don't start other agents.
- Make your own engineering decisions, and don't ask questions: nobody will answer. Where the brief leaves a size open, choose it.
- Look at renders of your part before you finish.

## When you are done

Write `{{DIR}}/notes.md`: what you built, each size you chose and why, what you checked, and anything in ryucad that got in your way. Then stop. Don't commit, push or open anything.
