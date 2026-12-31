Another layout, found by the reviewer of #2408. In metres, both unrotated:

- cone: r 0.002, h 0.02, base centre at the origin, axis +z
- block: low corner (0.0009160891540500345, -0.00034795881518058855, 0.000999970481378055), size 0.00008391084594996557 x 0.0009941680433731101 x 0.009000000000000001

| build | subtract | intersect | unite |
|---|---|---|---|
| main at ced742ae5 | returned, `mass` fails at default options | the same | the same |
| #2408 at 7733f16e8 | as main | as main | refused, `Uncertain` |
| #2352's branch at c7e60a4a9 (not a PR yet) | as main | as main | right: 9 faces, measures at default options |

The bodies that fail at default options do measure at every chord set, 1 mm to 1 um: subtract 8.304814554e-8, intersect 7.276584357e-10, unite 8.379893887e-8 m³. Those add up with the cone's 8.377580410e-8 and the block's 7.507933338e-10. `check` finds nothing, and the mesh has no faults at 100, 10 or 1 um. So the subtract and intersect stay open here.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
