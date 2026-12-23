# Pitfalls in this version

Each line names the issue that tracks it. Every recipe repeats the pitfalls
it meets.

- **A hole whose every point misses only warns** (#1944): `rebuild` and `feature add` answer ok with a `feature_no_effect` warning, and the part has no hole. On a face, the sketch's x and y run the face's way, not yours: read the frame `feature add` answers for the sketch (or `ryucad sketch get`), place points in it, and after a hole read its warnings' `hint` and `at`.
- **A spaced unit breaks a query** (#1987): in `query:` text and `inspect --edges/--faces`, terms split on spaces, so `radius=25 mm` is refused `query_invalid` ("mm isn't a term"); write `radius=25mm`.
