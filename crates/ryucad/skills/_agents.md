# AGENTS.md for a ryucad project

This folder is a ryucad project (written by ryucad {{version}}): CAD as JSON
feature files, rebuilt the same way every time.

- **Start with `ryucad docs`**: the workflow, recipes and pitfalls. If the
  `ryucad-start` skill is installed, it says the same.
- **The loop:** inspect (`ryucad feature list <part>`, `ryucad inspect
  <part>`), write, `ryucad rebuild <part>`, `ryucad check`, then `ryucad render
  <part> --out <file>.png` and look (it leaves out the sketches features
  consume; `--sketches` draws them too, `--no-sketches` none).
- **For a build of more than a few features**, use the Python client
  (`ryucad docs python`): one `part.ensure` per part in one `batch`.
- **Units:** bare numbers take the project's unit (`ryucad.json`); answers
  give every length in metres and in the project's unit beside it
  (`radius_m` and `radius`, `"12 mm"`).
- **Commit** `ryucad.json` and `parts/`. Renders, exports and meshes are
  derived: never commit them.
- **Every command's `--help`** ends with the guide for it.
