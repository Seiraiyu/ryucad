A flat face where an arc touches one of its straight edges 1 um from the corner they share, and parts from it again, is valid by tolerance but can't be measured or meshed at some chords.

**Reproduce** (mm; the cone stands on its base at the origin, the block is given by its size and low corner)

- Cone r 100, h 100; block 20 x 50 x 85 at (60, -0.001, 20); unite, or the block less the cone.

At #2347's ac85f056b, `check` and `check_intersections` return nothing on the result, and `mass` with its default options gives `InvalidMeasure(Unsupported)`. Finer chords mesh it. The face is the block's bottom: the arc the cone cuts in it is tangent to the block's side 1 um from their corner, so between corner and touch the face is a strip thinner than the edges' tolerance.

Nine of the 4,320 plane-grid booleans around #2344 end this way (4 blocks less a cone, 5 unites, all with the block's side at y = -0.001). From f1227e2c9, #2347 refuses them (`Uncertain`) rather than return a body that meshes only by luck. The cone less the block and their intersection don't keep that face, and are right.

**Wanted:** the mesher takes edges of one face that touch within their tolerance, at any chord. Then #2347's guard can stop refusing these (`pinched` in `check/marked.rs`).

🤖 Generated with [Claude Code](https://claude.com/claude-code)
