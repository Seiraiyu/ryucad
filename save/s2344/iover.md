A box whose edge or corner stands less than about 1 µm out of a sphere, cylinder, torus or cone, and is otherwise inside it, adds nothing to a join. `unite` returns the bare solid as a success, and `intersect` returns the whole box. The kernel's resolution is 10 nm, so this is up to a hundred times what it should tell apart. Box size doesn't matter.

**How often.** 24,000 random boxes of 0.05 to 10 mm, with an edge, a corner or a post's lid within 1.2 µm of the surface, 6,000 on each solid. Main cbb25adfe and #2523's head (e86a38d8d) give the same 3,214 here:

| Farthest the box stands out | Joins that add nothing |
|---|---|
| 20 to 100 nm | 534 |
| 100 to 300 nm | 944 |
| 300 to 600 nm | 1,001 |
| 600 to 800 nm | 508 |
| 800 nm to 1 µm | 213 |
| 1 to 1.7 µm | 14 |

By solid: cylinder 1,623, cone 719, torus 451, sphere 421. The boxes run up to 14 mm on a side.

**An exact layout,** the same on both. Metres.

- Cylinder of radius 0.04166116664746867, height four times that, base centre at the origin, axis +z (`primitive::cylinder`).
- Box 0.009098418484836165 x 0.007174110268331899 x 0.0097397478436432, low corner (0.004104473286522574, -0.031242122094007715, 0.07176061752665258), x axis (-0.9987875721706345, -0.04922789531850391, 0), z axis (0.04922789531850391, -0.9987875721706345, 0). The operation keys are 1, 2 and 9.

One edge of the box, 7.2 mm long and parallel to the axis, stands 905 nm out of the wall. The sliver outside is 5.8 µm by 0.9 µm in section.

- `unite` returns the cylinder's three faces and nothing else.
- `intersect` returns all six faces of the box.
- `subtract` is refused (`NonManifold`), at one end of that edge.

A point in the lost sliver has x, y = (-0.004502017238443395, -0.0414176573782783), 0.45 µm outside the wall.

**Likely cause.** From reading, not proven: a touch reaches 100 tolerances (`tol::touch_reach`), which is 1 µm for an exact edge. The cuts lie that close to the box's edge, so they are taken for touches. Nothing then divides the box, and one point speaks for all of it.

**Wanted.** The sliver made, or the boolean refused.

#2522 is the same loss for boxes only a few micrometres across, where more than 1 µm goes missing. It left these out.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
