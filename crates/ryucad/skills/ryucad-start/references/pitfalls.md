# Pitfalls in this version

Each line names the issue that tracks it. Every recipe repeats the pitfalls
it meets.

- **On a face, the sketch's axes run the face's way** (#1944): read the `frame` `feature add` answers for the sketch (or `ryucad sketch get`) and place points in it. A hole whose every point misses is refused `operation_no_effect`; each `skipped` warning's `hint` and `at_m` say where the point fell.
- **A spaced unit breaks a query** (#1987): in `query:` text and `inspect --edges/--faces`, terms split on spaces, so `radius=25 mm` is refused `query_invalid` ("mm isn't a term"); write `radius=25mm`.
