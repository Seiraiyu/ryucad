# Release checklist: before you call a board done

Work through it in order, and tell the person what you found at each step.

1. **DRC has no errors.** Run `ryueda board drc main`; it exits 1 on any error. Each warning is fixed or accepted with a reason (`ryueda board waive main <finding ID> --reason "…"`).
2. **Every net is routed.** `ryueda board status main` shows `open: 0`.
3. **Every layer, looked at.** Render each one and open it. Look for slivers, acid traps, necked tracks, isolated copper and odd shapes. DRC can pass a board a person would reject.

   ```sh run=divider
   ryueda board render main --out top.png --layer copper.top
   ryueda board render main --out bottom.png --layer copper.bottom
   ryueda board render main --out silk.png --layer silk.top --layer mask.top
   ryueda board render main --out all.png --findings
   ```

4. **Designators.** Each one is readable: not under a part, not on a pad, not upside down. Fix them with `--ref-at`, and use `ryueda board find-site main --designator R3` to find a place.
5. **Manufacturability.** DRC judges annular rings, drill to copper, silk on pads, mask slivers, copper to the board edge, copper slivers and acute angles against the board's preset, so check the preset is your fab's (`ryueda preset show <preset>`). Read every warning of these codes; `ryueda errors` says what each means.
6. **Outputs.**

   ```sh run=divider
   ryueda board export main --out fab
   ryueda board export main --out ipc --format ipc2581
   ryueda board mcad main --out mcad
   ```

   - `export` writes Gerber X2 and Excellon with a `manifest.json` naming each file, and refuses a board with DRC errors unless `--allow-errors`.
   - `--format ipc2581` writes IPC-2581, for fabs that take it.
   - **Part numbers, for an assembled board.** `export` warns (`bom_unidentified`) when BOM lines have no maker part number: give each part one (`ryueda libcomp edit <part> --mpn … --manufacturer …`), or tag one that isn't fitted (`ryueda tag R3 --add dnp`). A bare board can be ordered without them; say which it is.
   - `board mcad` writes the PCBA for ryucad (the enclosure).
   - `ryueda board model3d main` says what the 3D view draws: each part's models and poses, or a `placeholder` and why (`no_model`: give the footprint a model; `scaled`: ryucad places models rigidly; `no_mesher`: install ryucad; `mesher_too_old`: update ryucad, `mesher_error` names the version found and the one needed; `mesh_failed`: `error` is ryucad's). `--out DIR` waits for the meshes and writes them as `<key>.mesh` with their colours.
7. **Review.** `ryueda review brief --board main --out brief` gathers everything for a reviewer (see `ryueda-review`).
8. **Commit, then release.** `ryueda check` passes, commit, then `ryueda release propose` (see `ryueda-start`'s project and Git).
