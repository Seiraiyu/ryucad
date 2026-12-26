# Errors in Python

A refusal raises `ryucad.RyucadError` with `code`, `message`, `details`, and
`op` and `method` when a batch's op failed (nothing in the batch was
written). Its class says whose it is: `FixableError` (fix and retry),
`UsageError`, `ProjectError` (no project: run `ryucad init`), `ExternalError`.

| Code | Why | Fix |
|---|---|---|
| `project_not_found` | `connect` was given a folder with no project. | `ryucad init --unit mm` in it first. |
| `invalid_document` | A param the method doesn't take, e.g. `mass(part=…)`. | The message lists the fields: `mass(of="housing")`. |
| `rebuild_failed` | A feature doesn't build. | `answer["rebuild"]` names it and why. |
| `not_found` | A face or edge name that isn't there. | `inspect` again; names come from it. |
| `operation_no_effect` | A feature would change nothing: every tool missed its targets or lay inside them (each in `details["skipped"]`, with its `hint`). | Move the points or the tool onto the part, or send `allow_no_effect=True` (on the feature, or on `ensure`) to write it anyway. |

Client errors: `NotInstalled` (no ryucad found: install it, or set
`RYUCAD_EXE`), `Incompatible` (ryucad too old for the client),
`SessionClosed`.
