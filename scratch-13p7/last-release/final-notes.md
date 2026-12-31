## What's Changed
* Pick of #2318 into release/0.13: Windows's file events directly (#2264, #1778, #2312) by @stonelyd in https://github.com/Seiraiyu/ryucad/pull/2362
* release/0.13: v0.13.6's fixes by @stonelyd in https://github.com/Seiraiyu/ryucad/pull/2406


**Full Changelog**: https://github.com/Seiraiyu/ryucad/compare/v0.13.5...v0.13.6


## The fixes
* **Combining a box with a cone no longer loses the cut.** Cutting, joining or intersecting a cone and a flat-sided shape could quietly leave the cone whole, drop the added material or give a wrong solid, often with small boxes. The cases we found now build correctly or are refused with an error (#2344); a few rare ones at tiny offsets remain, under the known issues. **If you combined flat-sided shapes with cones in an earlier version, rebuild those parts and compare the volume from `ryucad mass`.**
* **Some cuts at a cone's tip now fail where they silently gave the wrong shape.** With a small box at the tip, `intersect` could return the whole box, and `subtract` or `unite` could lose the box, with no error. Where the kernel can tell, these now fail with `boolean_failed`, so a part that rebuilt before may now report an error (#2355; building them correctly is still to come). In every such case we checked, the old shape was wrong.
* **Cuts through an imported cone's tip are valid.** A few gave a body with a point slightly off its face, reported as a success (#2314).
* **A drawing says when a section view's cut is invalid.** The view now fails with `drawing_view_failed`, reason `invalid_body`, where it would have been drawn (#2316).
* **`ryucad check --holes` takes seconds, not minutes.** On the two parts we timed it went from 71 and 88 seconds to under 4 (#2286).
* **`ryucad release check --results` no longer warns about unchanged parts.** It warned `release_result_changed` for every released part with a STEP import. If a feature does fail to rebuild, the warning now names it and says why (#2327).
* **`ryucad interference` is fast again on projects larger than the daemon's memory budget** (`session.max_memory`). In our 10,000-part benchmark, asking again after moving one part went from about 30 seconds to 0.5, and the daemon stays near its budget. The first full check of that project is a little faster, but still takes about two minutes (two and a half in v0.13.5); it misses our own limit of 120 seconds by 2 to 14 seconds, which is planned to be fixed in v0.14.0 ([#2414](https://github.com/Seiraiyu/ryucad/issues/2414)). The slowdown after a move began in v0.13.0 (#2371).
* **On Windows, the daemon no longer misses edits in a very large burst**, such as a `git checkout` that touches thousands of files (#2312), or hangs when it stops watching a folder (#2264).

## Known issues
* **Some cuts exactly along a cone's axis are still refused**, as in v0.13.5: `boolean_failed`, or `drawing_view_failed` for a section view. The fixes come with v0.14.0. Until then, move the tool or the section sideways by 0.001 mm:
  * A flat cut or a section view through the axis of a cone taller than its base radius, tip included (#2293): move it either way.
  * A box cut with an edge on the axis, through the tip of a cone about 1.8 times as tall as its radius or more (#2337): move the box off the axis, so that it cuts slightly less. Moved the other way, it can still be refused.

  This worked for cutting and intersecting on every cone we tried, from 3 mm tall on a 10 mm radius to 100 mm tall on a 1 mm radius.
* **Some cuts through a steep cone's tip build with the cone's curved face missing from the picture**, as in v0.13.5 ([#2396](https://github.com/Seiraiyu/ryucad/issues/2396)). We saw it with boxes turned about the cone's axis. `ryucad render` gives no warning, and STL export usually refuses but can write the file. `ryucad check` reports it, so run it after cutting a cone through its tip. In one join we know, `check` passes and only `ryucad mass` and STL and 3MF export fail (#2353), so run `mass` too. Keeping the box's edge off the axis, or turning the box slightly, often avoids it. The fix comes with v0.14.0.
* A few cuts at a cone's tip can still give a slightly wrong shape, as in v0.13.5 (#2355). We know of two, both with a needle-thin cone as the tool (about 0.03 mm across at its base), wrong by up to 0.008 mm. In one, `subtract` leaves the cone uncut and warns `feature_no_effect`. In the other, `intersect` and `unite` are wrong with no sign.
* With a very long box edge along a cone's axis (5 m to each side of the tip in our tests), `intersect` can come back empty with no error (#2354). From about 0.3 m to each side, some other cuts through the tip are refused too (#2343). Use a cutting box no bigger than you need.
* **A box that all but touches a cone's side can come out wrong with no error**, as in v0.13.5 (#2351). It takes a corner or edge within about 0.0001 mm of the cone, which round sizes rarely give.
  * **What happens:** `subtract` can leave the cone uncut, `unite` can drop the box, and `intersect` can return the whole box.
  * **How to tell:** for `subtract` and `unite`, `ryucad rebuild` and `ryucad check` warn `feature_no_effect`. A wrong `intersect` gives no sign, so compare its volume (`ryucad mass`) with the box's.
  * **A joined box can also leave a body with a crossed face** (#2353). `ryucad rebuild`, `render` and STEP export give no warning. In at least 37 of the 40 cases we know, `ryucad check` fails, STL and 3MF export fail with `export_mesh_faults`, and `mass` with `measure_failed`; the other two or three give no sign. These joins are planned to be refused from v0.14.0.
  * **What to do:** move the box 0.001 mm along the cone's axis, or 0.01 mm on a cone more than about 100 times as tall as its radius, then check the volume. That worked in every layout we tried. Sliding it along the side that nearly touches often doesn't help.

  Other cuts this close to touching fail with `boolean_failed` (#2352); the same move cured those we tried.
* `ryucad sheet`, `inspect` and `mass` (#1950), and a render of the folded part, still answer ok with the last shape that built after a feature fails. Run `ryucad rebuild` or `ryucad check`: they name the failed feature.
* `ryucad inspect` of a whole large assembly needs a lot of memory, as in v0.13.5: about 1.7 GB more at 1,000 parts in our benchmark, where each part appears ten times. It lists every face and edge at every place a part appears. Name one part's place instead, such as `ryucad inspect top gearbox/cover`, or inspect a subassembly by its own name ([#2420](https://github.com/Seiraiyu/ryucad/issues/2420)).
* `ryucad feature add` and `feature edit` don't warn when the part no longer builds (#2254). It is fixed on main, not in this release.
* In the window, a click may need repeating if a request starts or ends during it, on three rows: the bar shown while comparing, the motion tile's Stop showing, and Cancel in the Check out dialog (#2195).
