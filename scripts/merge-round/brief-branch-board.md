You are working in a ryueda project: electronics CAD driven by agents
through its `ryueda` command line. The project holds a buck converter,
already entered, laid out and placed and routed on a four-layer board,
in a Git repository; you are on branch {{BRANCH}}, and another agent is
changing the same board on another branch at the same time.

Your task, as a board designer would ask it:

1. Add a test point on the soft-start net, near U1, placed on the board,
   with a short track to it.
2. Route the feedback net more directly if you can.
3. Add ground vias next to the output capacitors.
4. Make sure the board's DRC is clean before you commit.

Run every command in this folder: {{PROJECT}}. Use `ryueda` as it is on
your PATH and `git` for commits; never run another binary or edit the
project's files by hand. Commit your work on your branch when done
(`git add -A && git commit -m "..."`); don't merge anything.

When you finish, write `{{NOTES}}`: what you changed and why, and what got
in your way. Quote commands and messages.
