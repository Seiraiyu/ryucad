# Comparison sets: two kernels over the same seeded booleans

Scratch, never merged. It builds every harness against two commits, runs each on both, and compares the results
row by row. Everything is seeded; the only input files are STEP files already committed under `crates/ryustep/tests`.

## Run it

1. Make your own scratch branch from this one. In `.github/workflows/bars.yml` put your full commit in place of
   `PUT-YOUR-FULL-COMMIT-HERE` (kernel `N`). `B` is main at 420a1f36c; change it if your branch starts elsewhere.
2. Push, then `gh workflow run bars.yml --ref <your scratch branch>`. Never dispatch on a PR's own head.
   36 parts, 6 at a time.
3. `gh run download <run id> -D out` (artifacts `out-*` are kept 7 days; `bins-*` hold the test binaries, 3 days).
4. `python3 sets/all.py B N out` prints counts per set (same, built->refused, refused->built, built otherwise, only in
   one) and writes each changed row to `diff-BN.txt`. Check that "only B" and "only N" are 0 and that no `unread` or
   `PANIC` row shows, and look for `PART ... nonzero` in the job logs: a part that died compares as fewer rows.

## Sets (`list.sh` lists the parts, `one.sh` runs one)

- `mt` 90,000 near touches; `ty` tiny boxes and `rt` rotated ones; `zt8`, `near`, `win`, `corner`, `round`, `rvl`, `sph`, `sw`:
  boxes against cones, cylinders, spheres and tori near rims, tips and tangencies; `hs-*` result hashes of seeded poses;
  `ord` drills on the committed STEP files.
- `h2` prints only suspicious rows, so two kernels' counts differ there; `box` is the same 24,000 layouts with every
  result (72,000), and `aim` 15,000 layouts aimed at tangencies (45,000).

## Judge what differs

A volume isn't enough: a body can be wrong by a sliver. `j2/mod.rs` has two judges: `point_in_body`, and the winding number
of a fine mesh, against where points lie by the operands' own surfaces. `zz_j2aim` and `zz_j2l2` have it built in, and
`judges/` holds the same harnesses for the other sets (copy one beside `j2/` in `crates/ryukei/tests`, `zz_j2ord` in
ryustep's). Environment:

- `J2LIST=<file>`: the rows to judge, one a line, as `diff-BN.txt` names them (`A123 S`; for `box`, `L123 S` with
  `BODY=<b>` and `ONLY=<seed>`). Without `J2ALL`, each prints `J2 <row> | RIGHT`, `WRONG`, `LOOK` or `refused`.
- `LIST=<file>` (`aim`): seeds alone, with `SHARD=0 PART=0 OF=1 PARTS=1 N=100000`.
- `CHORD=1e-7 NEARK=0.4`: the fine mesh, for every row the first pass calls `LOOK`, `RIGHT` or `NOMESH`. Never a chord below 1e-7.
- `SHOW=1` prints the points that disagree.

`judges/*.sh` are the scripts I ran, as examples; their paths are my machine's. `point_in_body` is itself wrong beside slivers
and small pockets (#2416), so where the judges disagree, look at an exact point by hand. On #2523 the mesh was right
each time.

## The same cases on every machine

The harnesses place their tools with `turns/pm.rs` (`psin`, `pln` and so on, `ryukei::math` underneath), never with
f64's own methods, which come from the operating system. Before that, one last bit made a few layouts refused on Linux
build on macOS (A5618 and A9411). Rows from before the change don't match rows after it: compare like with like.
