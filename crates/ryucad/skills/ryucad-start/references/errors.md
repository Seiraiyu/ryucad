# Errors and their fixes

`ryucad errors` lists every code; `ryucad errors <code>` gives one's details.
These are the ones you will meet first.

| Code | Why | Fix |
|---|---|---|
| `project_not_found` | No `ryucad.json` here or above. | `ryucad init --unit mm`, or `-C <project folder>`. |
| `not_found` | A part, feature, face or edge name that isn't there. | `ryucad feature list <part>`, `ryucad inspect <part>`; names come from `inspect`. `solids` lists the part's solid keys; an inserted solid is `<insert>/<source key>`. |
| `invalid_param` | A flag the feature type doesn't take, or a reference in the wrong place. | Read the message. `ryucad feature types` lists each type's fields. A mate's connector starts with the assembly: `drive/h/flange/<name>`. |
| `unit_mismatch` | A bare number where a length was wanted, in a parameter. | Give the unit: `param set p w="100 mm"`. |
| `rebuild_failed` | The feature was written but doesn't build. | Read `details.parts[].features[]`: the failing feature's `error`. Edit it or `ryucad undo`. For an assembly, `details.placed[]` holds the parts it places that fail, each with its `features`. |
| `rebuild_failed`, whose feature error is `invalid_extent` | A hole or extrude would cut nothing: it points away from the solid; a hole's place that drills away from its targets is refused when written. | For a hole at a sketch, put the sketch on the face it enters or give it `--reverse`; for a place, turn it with `--reverse`. See `ryucad docs holes`. |
| `operation_no_effect` | The feature would change nothing: every tool missed its targets or lay inside them (each in `details.skipped`, with its `hint`). Nothing was written. | Move the points or the tool onto the part. To write it anyway, `--allow-no-effect` (`allow_no_effect: true`). |
| `conflict` | `--expect` was given and the part changed since. | Read the part again, then write with the new `revision`. |
| `conflict`, with `details.tries` | Somebody kept saving the file in `details.path` while your command ran. Their file is kept and nothing of your command was written. | Ask again once nobody is saving the project's files. |
| `reference_query_empty` | A `query:` reference matches nothing in the part as the features before it leave it. | Run the query through `ryucad inspect <part> --edges` (or `--faces`) and loosen a term. |
| `reference_query_ambiguous` | A `query:` in a field that takes one reference matches several. | `details.matches` lists them: add a term (`z=max`, `feature=`, `solid=`) until one is left. |
| `query_invalid` | A query with a term it doesn't take, or that doesn't say edges or faces. | `details.term` is the one at fault and `details.keys` the terms it takes; add `edge` or `face` where the field doesn't say. |
| `ensure_empties_part` | A `part.ensure` lists no features for a part that has some. | List the features to keep, or send `empty: true` to clear the part. |
| `no_live_session` | `undo` and live views need the project's daemon. | Drop `--no-daemon` (and `RYUCAD_NO_DAEMON`). |
| `usage` | Bad arguments. | `ryucad <command> --help`. |

An error that names an op (`details.op`) came from that op of a batch; nothing
in the batch was written.
