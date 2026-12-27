# Pitfalls in this version

Each line names the issue that tracks it. Every recipe repeats the pitfalls
it meets.

- **A spaced unit breaks a query** (#1987): in `query:` text and `inspect --edges/--faces`, terms split on spaces, so `radius=25 mm` is refused `query_invalid` ("mm isn't a term"); write `radius=25mm`.
