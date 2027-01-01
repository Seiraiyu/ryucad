## The fixes

* **Two commands changing one project at the same time no longer lose each other's edits** (#2553). An open window, another agent, a second command and `--no-daemon` now take turns: one process writes to a project at a time. In our test, two loops added 25 features each to one part at the same time: v0.13.7 kept 45 of the 50, this release all 50.
  * A write waits up to 30 seconds for another process to finish. Then it answers the **new error `busy`** (exit code 4), writes nothing, and names the process that is writing. Try again once that one is done.
  * A long import holds the project for as long as it runs. Reading still works meanwhile.
  * This covers one user on one machine. It doesn't cover two people on a shared folder, or a text editor or Git changing the files.
  * If edits were lost before this release, `ryucad doctor` finds the features left behind (`orphan_feature`) and offers a repair.
* **A command waits longer for a slow daemon to start:** up to 60 seconds while the daemon is alive, where it was 5 (#1875). Before, on a busy computer, the command gave up and did the work itself.
* **Ctrl+C stops what it should.**
  * When `ryucad` can't reach its daemon and runs a long command itself, Ctrl+C now cancels it (#2587). Once the command has begun writing files, it finishes them first; a second Ctrl+C ends it at once, and `ryucad doctor` then checks the project.
  * An edit still waiting its turn is dropped when you press Ctrl+C, instead of being made later (#2620).
* **An edit made just before you close the window isn't lost** (#2628). The window waits for it. After 2 seconds it says *Not saved yet* and lets you stay, or close and perhaps lose the change. On a Mac this covers Quit as well. If you log out of a Mac at that moment, the log out stops and you have to ask for it again.
* **Cancel stops a model's shapes from loading** (#2574), and the window offers to load the rest. Before, Cancel made it take longer: 56 seconds instead of 27 in our test.
* **Edits no longer slow other requests in a repository with many branches** (#2588, #2613). With a window open, each edit made every other request wait. In our test, with 150 branches and 2,500 commits, a simple read took up to 0.8 s after an edit; now it takes about 0.01 s.

This release changes nothing in how shapes are built, so parts and their volumes are as in v0.13.7.

## Known issues
The wrong shapes below are the ones we know of; there may be others. `ryucad check`, or a look at the result and its volume, catches most of them. It doesn't catch all: a hole lost at a cone's tip (#2641) passes `check` with only a warning.

* **A box that all but touches a sphere, a cylinder or a torus can give a wrong solid with no error**, as in v0.13.5 to v0.13.7 (#2504). A fix is being tested for a later patch. It takes an edge or corner of the box within about 0.001 mm of the round surface, and usually much less. We saw it with boxes from under 1 mm to 12 mm.
  * **What happens:** `intersect` can return the whole box, and `join` can leave the box out. On a torus it can be worse: `join` can drop the whole torus and keep only the box, and `intersect` can return the whole torus. `cut` usually fails with an error, but it can also remove nothing.
  * **How to tell:** some of these warn `feature_no_effect` in `ryucad check`. An `intersect` that returns the box and a `join` that drops the torus give no sign at all: `rebuild`, `check` and STL export all succeed. Only the size is wrong, so compare the volume (`ryucad mass`) with what you expect. In one such join it was 64 mm³ instead of about 222,000.
  * **What to do:** move the box 0.001 mm towards or away from the round surface, then check the volume. That gave the right shape for all three operations on the nine boxes we tried it on.
* **Some cuts exactly along a cone's axis are still refused**, as in v0.13.5: `boolean_failed`, or `drawing_view_failed` for a section view. They are fixed on main, not in this release. Until then, move the tool or the section sideways by 0.001 mm:
  * A flat cut or a section view through the axis of a cone taller than its base radius, tip included (#2293): move it either way.
  * A box cut with an edge on the axis, through the tip of a cone about 1.8 times as tall as its radius or more (#2337): move the box off the axis, so that it cuts slightly less. Moved the other way, it can still be refused.

  This worked for cutting and intersecting on every cone we tried, from 3 mm tall on a 10 mm radius to 100 mm tall on a 1 mm radius.
* **Some cuts through a steep cone's tip build with the cone's curved face missing from the picture**, as in v0.13.5 ([#2396](https://github.com/Seiraiyu/ryucad/issues/2396)). We saw it with boxes turned about the cone's axis. `ryucad render` now names the missing faces, and `ryucad check` reports it. STL export usually refuses but can write the file, so run `check` after cutting a cone through its tip. In one join we know, `check` passes and only `ryucad mass` and STL and 3MF export fail (#2353), so run `mass` too. Keeping the box's edge off the axis, or turning the box slightly, often avoids it. It is fixed on main, not in this release.
* **A round hole can be lost when its wall passes almost exactly through a cone's tip**, as in v0.13.6 ([#2641](https://github.com/Seiraiyu/ryucad/issues/2641)). It takes a wall within about 0.00001 mm (10 nm) of the tip. We saw it with holes leaning 25° to 75° from the cone's axis.
  * **What happens:** `subtract` returns the whole cone, uncut. `intersect` fails with `body_emptied`, though the two shapes do overlap.
  * **How to tell:** `ryucad rebuild` and `ryucad check` succeed and only warn `feature_no_effect`. STL export and `render` say nothing.
  * **What to do:** move the hole 0.1 mm sideways, then check the volume. In 3 of 22 tries that was refused with `boolean_failed`; moving it the other way then worked. Moves of 0.001 and 0.01 mm were often refused.
* **`intersect` can return far too much when shapes touch all round**, as in v0.13.6 ([#2567](https://github.com/Seiraiyu/ryucad/issues/2567)). In the case we know, a torus is intersected in one step with a ball and a cylinder whose flat ends touch the torus all round. The result is 16,685 mm³ where 6,816 is right, more than the whole torus.
  * **How to tell:** `ryucad check` fails with `faces_intersect`. `rebuild` and STL export succeed with no warning.
  * **What to do:** move the cylinder 0.01 mm along its axis, so that its ends no longer just touch. That gave the right shape. Moving it sideways didn't help.
* **A hole that runs almost along the side of a large cone can be lost, though the cut and `ryucad check` report success**, as in v0.13.6 and v0.13.7 (#2355). A fix is being tested for a later patch. The hole we know is 2.4 mm across, in a cone 307 mm wide and 115 mm tall, and leans about 2° from its side. Whether it is lost depends on how it is turned about its own axis: 68 of 360 whole degrees lost it. Smaller cones with a 2 or 2.4 mm hole at round sizes lost none in 951 tries.
  * **What happens:** `cut` leaves the cone whole. `intersect` and `join` fail with an error where we tried them.
  * **How to tell:** only `ryucad rebuild` warns, that the cut "changes nothing". Look for that warning after a cut like this. `ryucad check` succeeds, and STL export writes the uncut cone.
  * **What to do:** turn the hole half way round about its own axis: give its feature an `--x` direction, and if the hole is still lost, the opposite one. That cured all 68. Smaller turns often didn't: 30° cured 35 of them. The hole's shape stays the same. Moving it didn't help, not even by 1 mm.
* **A needle-thin tool cutting a cone can give a slightly wrong shape**, as in v0.13.5 to v0.13.7 (#2355). The two cases we know have a needle about 0.03 mm across at its base, and are wrong by up to 0.008 mm. In one, `cut` leaves the cone uncut and warns `feature_no_effect`. In the other, `intersect` and `join` are wrong with no sign.
* With a very long box edge along a cone's axis (5 m to each side of the tip in our tests), `intersect` can come back empty with no error (#2354). From about 0.3 m to each side, some other cuts through the tip are refused too (#2343). Use a cutting box no bigger than you need.
* **A box that all but touches a cone's side can come out wrong with no error**, as in v0.13.5 (#2351). It takes a corner or edge within about 0.0001 mm of the cone, which round sizes rarely give.
  * **What happens:** `subtract` can leave the cone uncut, `unite` can drop the box, and `intersect` can return the whole box.
  * **How to tell:** for `subtract` and `unite`, `ryucad rebuild` and `ryucad check` warn `feature_no_effect`. A wrong `intersect` gives no sign, so compare its volume (`ryucad mass`) with the box's.
  * **A joined box can also leave a body with a crossed face** (#2353). `ryucad rebuild` and STEP export give no warning; `ryucad render` now names the missing face. In at least 37 of the 40 cases we know, `ryucad check` fails, STL and 3MF export fail with `export_mesh_faults`, and `mass` with `measure_failed`; the other two or three give no sign. On main these joins are refused instead.
  * **What to do:** move the box 0.001 mm along the cone's axis, or 0.01 mm on a cone more than about 100 times as tall as its radius, then check the volume. That worked in every layout we tried. Sliding it along the side that nearly touches often doesn't help.

  Other cuts this close to touching fail with `boolean_failed` (#2352); the same move cured those we tried.
* `ryucad sheet`, `inspect` and `mass` (#1950), and a render of the folded part, still answer ok with the last shape that built after a feature fails. Run `ryucad rebuild` or `ryucad check`: they name the failed feature.
* `ryucad inspect` of a whole large assembly needs a lot of memory, as in v0.13.5: about 1.7 GB more at 1,000 parts in our benchmark, where each part appears ten times. It lists every face and edge at every place a part appears. Name one part's place instead, such as `ryucad inspect top gearbox/cover`, or inspect a subassembly by its own name ([#2420](https://github.com/Seiraiyu/ryucad/issues/2420)).
* `ryucad feature add` and `feature edit` don't warn when the part no longer builds (#2254). It is fixed on main, not in this release.
* In the window, a click may need repeating if a request starts or ends during it, on three rows: the bar shown while comparing, the motion tile's Stop showing, and Cancel in the Check out dialog (#2195).
* Boring a small block cut from a very large ring (78 m radius in our case) can leave faces that can't be meshed, though `rebuild` gives no warning, as in v0.13.7 (#2583). A fix is being tested for a later patch. `ryucad check` reports it, and STL export refuses.
* **Ctrl+C on a long command can be missed** if it comes just after the command reached the daemon and before the daemon has begun on it (#2768). The command then waits 5 seconds, says "cancel sent", and exits; the request is stopped as it leaves. No file changed in our tests. v0.13.7 does this too. We measured it with `ryueda`.
* With `--no-daemon`, a write that waits for another process says nothing until it answers `busy` after 30 seconds (#2686). It is fixed on main, not in this release.
* **Two of our own speed limits are missed in this release:**
  * `ryucad interference` on a 10,000-part assembly with nothing stored yet took 129 s; our limit is 120 s (#2414). v0.13.6 was about as slow. It is fixed on main, not in this release.
  * A script that starts one `ryucad` process per call took 1.29 times as long with a window open; our limit is 1.25. The figure varies a lot from run to run: in five more runs this release met the limits four times, and so did v0.13.7.
* One of our tests holds an out-of-date value for the mass of an imported model, 4 parts in a billion off (#2389). v0.13.8 and v0.13.7 give the same mass, to the last bit.
